use std::{
    env,
    path::PathBuf,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use isolated_agent_workbench::{approval::HostOperatorAuthority, approval_store::ApprovalStore};
use serde_json::json;

fn default_store_path() -> PathBuf {
    if let Ok(path) = env::var("WORKBENCH_APPROVAL_STORE") {
        return PathBuf::from(path);
    }
    PathBuf::from(".workbench-approvals.json")
}

fn default_operator_name() -> String {
    env::var("WORKBENCH_OPERATOR_ID")
        .or_else(|_| env::var("USERNAME"))
        .or_else(|_| env::var("USER"))
        .unwrap_or_else(|_| "host-operator".to_owned())
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn usage() -> &'static str {
    "Usage: workbench-approve [--store <path>] [--operator <id>] [--now <epoch_secs>] <command>
     Commands:
       list
       approve <request_id>
       deny <request_id> --reason <reason>
       revoke <request_id> [--reason <reason>]
       audit"
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1).peekable();
    let mut store_path = default_store_path();
    let mut operator_id = default_operator_name();
    let mut now_override: Option<u64> = None;

    while let Some(arg) = args.peek() {
        match arg.as_str() {
            "--store" => {
                args.next();
                let val = args
                    .next()
                    .ok_or_else(|| "--store requires a path".to_owned())?;
                store_path = PathBuf::from(val);
            }
            "--operator" => {
                args.next();
                operator_id = args
                    .next()
                    .ok_or_else(|| "--operator requires an identifier".to_owned())?;
            }
            "--now" => {
                args.next();
                let raw = args
                    .next()
                    .ok_or_else(|| "--now requires an epoch seconds value".to_owned())?;
                now_override = Some(
                    raw.parse::<u64>()
                        .map_err(|_| "--now must be an unsigned integer".to_owned())?,
                );
            }
            "--help" | "-h" => {
                println!("{}", usage());
                return Ok(());
            }
            _ => break,
        }
    }

    let command = args.next().ok_or_else(|| usage().to_owned())?;
    let now = now_override.unwrap_or_else(current_epoch_secs);
    let store = ApprovalStore::new(store_path);
    let operator = HostOperatorAuthority::new_host_verified(operator_id, "workbench-approve-cli")
        .map_err(|e| e.to_string())?;

    match command.as_str() {
        "list" => {
            let items = store.list_requests(now).map_err(|e| e.to_string())?;
            let out = serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?;
            println!("{out}");
            Ok(())
        }
        "approve" => {
            let request_id = args
                .next()
                .ok_or_else(|| "approve requires <request_id>".to_owned())?;
            let receipt = store
                .approve_as_host_operator(&operator, &request_id, now)
                .map_err(|e| e.to_string())?;
            // Print only grant metadata and token digest; never print raw grant secret to logs/stdout.
            let out = serde_json::to_string_pretty(&json!({
                "status": "approved",
                "request_id": receipt.request_id.as_str(),
                "approved_by": receipt.approved_by,
                "expires_at_epoch_secs": receipt.expires_at_epoch_secs,
                "grant_token_sha256": receipt.grant_token_sha256,
            }))
            .map_err(|e| e.to_string())?;
            println!("{out}");
            Ok(())
        }
        "deny" => {
            let request_id = args
                .next()
                .ok_or_else(|| "deny requires <request_id>".to_owned())?;
            let mut reason: Option<String> = None;
            while let Some(flag) = args.next() {
                if flag == "--reason" {
                    reason = Some(
                        args.next()
                            .ok_or_else(|| "--reason requires a value".to_owned())?,
                    );
                } else {
                    return Err(format!("unexpected argument '{flag}'"));
                }
            }
            let reason = reason.ok_or_else(|| "deny requires --reason <reason>".to_owned())?;
            store
                .deny_as_host_operator(&operator, &request_id, &reason, now)
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                json!({
                    "status": "denied",
                    "request_id": request_id,
                    "decided_by": operator.operator_id(),
                    "reason": reason,
                })
            );
            Ok(())
        }
        "revoke" => {
            let request_id = args
                .next()
                .ok_or_else(|| "revoke requires <request_id>".to_owned())?;
            let mut reason: Option<String> = None;
            while let Some(flag) = args.next() {
                if flag == "--reason" {
                    reason = Some(
                        args.next()
                            .ok_or_else(|| "--reason requires a value".to_owned())?,
                    );
                } else {
                    return Err(format!("unexpected argument '{flag}'"));
                }
            }
            store
                .revoke_as_host_operator(&operator, &request_id, reason.as_deref(), now)
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                json!({
                    "status": "revoked",
                    "request_id": request_id,
                    "decided_by": operator.operator_id(),
                    "reason": reason,
                })
            );
            Ok(())
        }
        "audit" => {
            let events = store.audit_trail().map_err(|e| e.to_string())?;
            let out = serde_json::to_string_pretty(&events).map_err(|e| e.to_string())?;
            println!("{out}");
            Ok(())
        }
        other => Err(format!(
            "unknown command '{other}'
{}",
            usage()
        )),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
