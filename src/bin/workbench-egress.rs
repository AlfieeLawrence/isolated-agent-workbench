//! A small forward proxy. It is the guest's only route out, it runs only while the
//! person has Internet switched on, and it refuses every non-public address.

use std::{env, net::SocketAddr, sync::Arc, time::Duration};

use isolated_agent_workbench::egress::{EGRESS_PORT, SiteList, is_public, parse_authority};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream, lookup_host},
    sync::Semaphore,
    time::timeout,
};

const MAX_HEAD: usize = 32 * 1024;

async fn refuse(client: &mut TcpStream, code: &str, reason: &str) {
    let body = format!("Isolated workbench: {reason}\n");
    let reply = format!(
        "HTTP/1.1 {code}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = client.write_all(reply.as_bytes()).await;
}

async fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    let found: Vec<SocketAddr> = timeout(Duration::from_secs(8), lookup_host((host, port)))
        .await
        .map_err(|_| "the site name could not be looked up".to_owned())?
        .map_err(|_| "the site name could not be found".to_owned())?
        .collect();
    // Every answer must be public, and the connection uses the address that was checked.
    if found.is_empty() || !found.iter().all(|address| is_public(address.ip())) {
        return Err("that address is not on the public internet".to_owned());
    }
    for address in found {
        if let Ok(Ok(stream)) = timeout(Duration::from_secs(8), TcpStream::connect(address)).await {
            let _ = stream.set_nodelay(true);
            return Ok(stream);
        }
    }
    Err("the site did not answer".to_owned())
}

async fn handle(mut client: TcpStream, sites: Arc<SiteList>) -> std::io::Result<()> {
    let _ = client.set_nodelay(true);
    let mut head = Vec::with_capacity(2048);
    let end = loop {
        if let Some(end) = head.windows(4).position(|part| part == b"\r\n\r\n") {
            break end + 4;
        }
        if head.len() > MAX_HEAD {
            refuse(
                &mut client,
                "431 Request Header Fields Too Large",
                "request is too large",
            )
            .await;
            return Ok(());
        }
        let mut part = [0u8; 4096];
        match timeout(Duration::from_secs(20), client.read(&mut part)).await {
            Ok(Ok(count)) if count > 0 => head.extend_from_slice(&part[..count]),
            _ => return Ok(()),
        }
    };
    let text = String::from_utf8_lossy(&head[..end]).into_owned();
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (
        first.next().unwrap_or_default(),
        first.next().unwrap_or_default(),
    );
    let tunnel = method == "CONNECT";
    let (authority, path) = if tunnel {
        (target, "")
    } else if let Some(rest) = target.strip_prefix("http://") {
        let at = rest.find('/').unwrap_or(rest.len());
        (
            &rest[..at],
            if at == rest.len() { "/" } else { &rest[at..] },
        )
    } else {
        refuse(
            &mut client,
            "400 Bad Request",
            "only web requests are allowed",
        )
        .await;
        return Ok(());
    };
    let (host, port) = match parse_authority(authority, if tunnel { 443 } else { 80 }) {
        Ok(found) => found,
        Err(reason) => {
            println!(
                "BLOCK {} {reason}",
                authority.chars().take(80).collect::<String>()
            );
            refuse(&mut client, "403 Forbidden", &reason).await;
            return Ok(());
        }
    };
    if !sites.allows(&host) {
        println!("BLOCK {host}:{port} not on the allowed list");
        refuse(
            &mut client,
            "403 Forbidden",
            "that site is not on the allowed list",
        )
        .await;
        return Ok(());
    }
    let mut server = match connect(&host, port).await {
        Ok(stream) => stream,
        Err(reason) => {
            println!("BLOCK {host}:{port} {reason}");
            refuse(&mut client, "403 Forbidden", &reason).await;
            return Ok(());
        }
    };
    println!("ALLOW {host}:{port}");
    if tunnel {
        client
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await?;
        server.write_all(&head[end..]).await?;
    } else {
        // One request per connection, so a later request can't name another host.
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {authority}\r\n");
        for line in lines.filter(|line| !line.is_empty()) {
            let name = line
                .split(':')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(
                name.as_str(),
                "host" | "connection" | "proxy-connection" | "keep-alive" | "proxy-authorization"
            ) {
                request.push_str(line);
                request.push_str("\r\n");
            }
        }
        request.push_str("Connection: close\r\n\r\n");
        server.write_all(request.as_bytes()).await?;
        server.write_all(&head[end..]).await?;
    }
    let _ = copy_bidirectional(&mut client, &mut server).await;
    Ok(())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> std::io::Result<()> {
    let sites = Arc::new(SiteList::parse(
        &env::var("WORKBENCH_EGRESS_SITES").unwrap_or_else(|_| "*".to_owned()),
    ));
    let slots = Arc::new(Semaphore::new(256));
    let listener = TcpListener::bind(("0.0.0.0", EGRESS_PORT)).await?;
    println!("READY");
    loop {
        let (client, _) = listener.accept().await?;
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return Ok(());
        };
        let sites = sites.clone();
        tokio::spawn(async move {
            let _ = handle(client, sites).await;
            drop(slot);
        });
    }
}
