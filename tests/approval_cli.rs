use std::{fs, path::PathBuf, process::Command};

use isolated_agent_workbench::{
    approval::{ActionApprovalSpec, ApprovalActionKind, CallerActor, DataDisclosure},
    approval_store::ApprovalStore,
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("iaw-approve-cli-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_spec(target: &str) -> ActionApprovalSpec {
    ActionApprovalSpec {
        action: ApprovalActionKind::WriteStagedOutputToHost,
        target: target.to_owned(),
        data_sent: DataDisclosure {
            summary: "Staged export manifest".to_owned(),
            byte_length: 256,
            content_digest:
                "sha256:abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".to_owned(),
        },
        destination: "approved-export-root".to_owned(),
        ttl_secs: 120,
    }
}

#[test]
fn host_cli_lists_approves_revokes_denies_and_audits_requests() {
    let dir = temp_dir("flow");
    let store_path = dir.join("approvals.json");
    let store = ApprovalStore::new(&store_path);
    let caller = CallerActor::McpCaller {
        client_id: "cursor".to_owned(),
        session_id: "sess-cli".to_owned(),
    };

    let r1 = store
        .enqueue_request(&caller, sample_spec("export-1"), 1000)
        .unwrap();
    let r2 = store
        .enqueue_request(&caller, sample_spec("export-2"), 1000)
        .unwrap();

    // Caller self-approval must fail.
    assert!(
        store
            .attempt_caller_approval(&caller, r1.as_str(), 1001)
            .is_err()
    );

    let bin = env!("CARGO_BIN_EXE_workbench-approve");

    // 1. list shows both pending requests.
    let list_out = Command::new(bin)
        .args([
            "--store",
            store_path.to_str().unwrap(),
            "--operator",
            "alfie",
            "--now",
            "1005",
            "list",
        ])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_stdout = String::from_utf8(list_out.stdout).unwrap();
    assert!(list_stdout.contains(r1.as_str()));
    assert!(list_stdout.contains(r2.as_str()));

    // 2. approve r1 via host CLI.
    let approve_out = Command::new(bin)
        .args([
            "--store",
            store_path.to_str().unwrap(),
            "--operator",
            "alfie",
            "--now",
            "1010",
            "approve",
            r1.as_str(),
        ])
        .output()
        .unwrap();
    assert!(approve_out.status.success());
    let approve_stdout = String::from_utf8(approve_out.stdout).unwrap();
    assert!(approve_stdout.contains(r#""status": "approved""#));
    assert!(approve_stdout.contains("grant_token_sha256"));

    // 3. revoke r1 via host CLI.
    let revoke_out = Command::new(bin)
        .args([
            "--store",
            store_path.to_str().unwrap(),
            "--operator",
            "alfie",
            "--now",
            "1015",
            "revoke",
            r1.as_str(),
            "--reason",
            "operator cancelled",
        ])
        .output()
        .unwrap();
    assert!(revoke_out.status.success());

    // 4. deny r2 via host CLI.
    let deny_out = Command::new(bin)
        .args([
            "--store",
            store_path.to_str().unwrap(),
            "--operator",
            "alfie",
            "--now",
            "1020",
            "deny",
            r2.as_str(),
            "--reason",
            "unexpected target",
        ])
        .output()
        .unwrap();
    assert!(deny_out.status.success());

    // 5. audit trail contains submitted, rejected_self_approval, approved, revoked, denied.
    let audit_out = Command::new(bin)
        .args([
            "--store",
            store_path.to_str().unwrap(),
            "--operator",
            "alfie",
            "--now",
            "1025",
            "audit",
        ])
        .output()
        .unwrap();
    assert!(audit_out.status.success());
    let audit_stdout = String::from_utf8(audit_out.stdout).unwrap();
    for expected in [
        "submitted",
        "rejected_self_approval",
        "approved",
        "revoked",
        "denied",
    ] {
        assert!(
            audit_stdout.contains(expected),
            "audit output missing '{expected}'"
        );
    }

    // 6. Tampered store file causes CLI to fail closed.
    let raw = fs::read_to_string(&store_path).unwrap();
    fs::write(&store_path, raw.replace("export-1", "tampered-1")).unwrap();
    let tampered_out = Command::new(bin)
        .args([
            "--store",
            store_path.to_str().unwrap(),
            "--operator",
            "alfie",
            "--now",
            "1030",
            "list",
        ])
        .output()
        .unwrap();
    assert!(!tampered_out.status.success());
    let tampered_stderr = String::from_utf8(tampered_out.stderr).unwrap();
    assert!(tampered_stderr.contains("integrity"));

    let _ = fs::remove_dir_all(&dir);
}
