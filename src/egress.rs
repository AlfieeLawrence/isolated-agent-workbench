//! Rules for the only way out of the guest network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const EGRESS_PORT: u16 = 3128;
pub const EGRESS_HOST: &str = "egress";

/// True only for addresses on the public internet. Private, loopback, link-local,
/// shared, and reserved ranges are refused, so the guest can't reach the host,
/// other containers, or the home or office network.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19)))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let s = ip.segments();
    // Global unicast only, without documentation, Teredo, or 6to4 ranges that
    // can carry a private IPv4 address.
    (s[0] & 0xe000) == 0x2000
        && !(s[0] == 0x2001 && (s[1] == 0x0db8 || s[1] < 0x0200))
        && s[0] != 0x2002
        && s[0] != 0x3fff
}

/// `*` allows any public site. Otherwise only the listed domains and their subdomains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiteList {
    Any,
    Only(Vec<String>),
}

impl SiteList {
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if text == "*" {
            return Self::Any;
        }
        Self::Only(
            text.split(',')
                .map(|site| site.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|site| !site.is_empty())
                .collect(),
        )
    }

    pub fn allows(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match self {
            Self::Any => true,
            Self::Only(sites) => sites
                .iter()
                .any(|site| host == *site || host.ends_with(&format!(".{site}"))),
        }
    }
}

/// Splits `host:port` and allows only the usual web ports.
pub fn parse_authority(text: &str, default_port: u16) -> Result<(String, u16), String> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, rest) = rest.split_once(']').ok_or("address is invalid")?;
        (host, rest.strip_prefix(':'))
    } else {
        match text.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        }
    };
    let port = match port {
        Some(port) => port.parse().map_err(|_| "port is invalid")?,
        None => default_port,
    };
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
    {
        return Err("address is invalid".to_owned());
    }
    if !matches!(port, 80 | 443) {
        return Err("only ports 80 and 443 are allowed".to_owned());
    }
    Ok((host.to_owned(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_and_special_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.17.0.1",
            "192.168.65.254",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "198.18.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
            "2002:7f00:1::",
            "2001:db8::1",
            "2001::1",
            "64:ff9b::7f00:1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "93.184.215.14", "2606:4700:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn site_list_matches_whole_labels() {
        let list = SiteList::parse("example.com, .python.org");
        assert!(list.allows("example.com") && list.allows("docs.python.org"));
        assert!(!list.allows("badexample.com") && !list.allows("example.com.evil.test"));
        assert!(!SiteList::parse("").allows("example.com"));
    }

    #[test]
    fn only_web_ports_are_allowed() {
        assert_eq!(parse_authority("a.test:443", 443).unwrap().1, 443);
        assert_eq!(
            parse_authority("[2606:4700::1]:443", 443).unwrap().0,
            "2606:4700::1"
        );
        for bad in ["a.test:22", "a.test:5432", ":443", "a b:443", "a.test:x"] {
            assert!(parse_authority(bad, 443).is_err(), "{bad}");
        }
    }
}
