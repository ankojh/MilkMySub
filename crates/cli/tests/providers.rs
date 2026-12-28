//! Integration tests for `connect`, `disconnect` and `use`.
mod common;

use common::{install_fake, install_fake_in, run_mms, sign_in_codex};
use serde_json::{Value, from_slice};

#[test]
fn connect_status_and_disconnect_codex() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "codex");
    sign_in_codex(&cli, "someone@example.com", 42);

    let connect = run_mms(home.path(), &["connect", "codex"]);
    assert!(
        connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&connect.stderr)
    );

    let after_connect = run_mms(home.path(), &["status", "--json"]);
    assert!(
        after_connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&after_connect.stderr)
    );
    let payload: Value = from_slice(&after_connect.stdout).unwrap();
    let subs = payload["subscriptions"].as_array().unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0]["provider"], "codex");

    let disconnect = run_mms(home.path(), &["disconnect", "codex"]);
    assert!(
        disconnect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&disconnect.stderr)
    );
    let stdout = String::from_utf8(disconnect.stdout).unwrap();
    assert!(
        stdout.contains("stays signed in") && stdout.contains("history"),
        "stdout:\n{stdout}"
    );

    let after_disconnect = run_mms(home.path(), &["status", "--json"]);
    assert!(
        after_disconnect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&after_disconnect.stderr)
    );
    let payload: Value = from_slice(&after_disconnect.stdout).unwrap();
    assert_eq!(payload["subscriptions"].as_array().unwrap().len(), 0);
}

#[test]
fn use_refuses_unfamiliar_path_without_yes_and_never_runs_it() {
    let home = tempfile::tempdir().unwrap();
    // Inside a folder outside the known install roots, not in current_dir directly.
    let cli = install_fake_in(&home.path().join("custom"), "codex");

    let output = run_mms(home.path(), &["use", "codex", cli.to_str().unwrap()]);
    assert!(
        !output.status.success(),
        "expected refusal, stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        !cli.with_extension("ran").exists(),
        "unconfirmed CLI was executed"
    );
}
