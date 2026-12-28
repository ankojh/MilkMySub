//! Runs the real `mms` binary in a temporary home folder with `mms-fake-cli`.
mod common;

use common::{app_data, install_fake, run_mms, sign_in_claude, sign_in_codex};
use mms_domain::ProviderId;
use mms_providers::StatusLine;
use mms_storage::Store;
use serde_json::{Value, from_slice, from_str, json};
use std::{env, fs};
use time::OffsetDateTime;

#[test]
fn status_json_reports_fake_codex_usage() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "codex");
    sign_in_codex(&cli, "someone@example.com", 42);

    let data = app_data(home.path());
    let mut store = Store::open(&data).unwrap();
    store.save_connected(ProviderId::Codex, true).unwrap();
    drop(store);

    let output = run_mms(home.path(), &["status", "--json"]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value = from_slice(&output.stdout).unwrap();
    let subs = payload["subscriptions"].as_array().unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0]["provider"], "codex");
    assert_eq!(subs[0]["problem"], Value::Null);
    let meters = subs[0]["snapshot"]["pools"]["known"][0]["meters"]["known"]
        .as_array()
        .unwrap();
    assert_eq!(meters.len(), 1);
    assert_eq!(
        meters[0]["reading"]["known"]["usage"]["percentage"]["used"],
        42.0
    );
    assert_eq!(meters[0]["duration_seconds"]["known"], 18_000);
}

#[test]
fn claude_limits_from_a_helper_in_another_folder_survive_status() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "claude");
    sign_in_claude(&cli);

    let data = app_data(home.path());
    let mut store = Store::open(&data).unwrap();
    store.save_connected(ProviderId::ClaudeCode, true).unwrap();
    drop(store);

    // Put the helper in a separate folder from the running `mms` binary.
    let helper_dir = home.path().join("desktop-app");
    fs::create_dir_all(&helper_dir).unwrap();
    let helper = helper_dir.join(format!("milkmysub-status-line{}", env::consts::EXE_SUFFIX));
    fs::write(&helper, "").unwrap();

    let claude_dir = home.path().join(".claude");
    let line = StatusLine::new(
        &claude_dir,
        &home.path().join("managed"),
        Some(&helper),
        &data,
    );
    let command = line.look().with_helper.unwrap();
    fs::create_dir_all(&claude_dir).unwrap();
    let settings = json!({ "statusLine": { "type": "command", "command": command } });
    fs::write(claude_dir.join("settings.json"), settings.to_string()).unwrap();

    // First run establishes `sign-in.json` for this sign-in without clearing it.
    let first = run_mms(home.path(), &["status", "claude", "--json"]);
    assert!(
        first.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let status_dir = data.join("status-line");
    let link_text = fs::read_to_string(status_dir.join("sign-in.json")).unwrap();
    let link: Value = from_str(&link_text).unwrap();

    let now = OffsetDateTime::now_utc().unix_timestamp();
    let limits = json!({
        "link": link,
        "five_hour": { "used": 23.5, "resets_at": now + 2 * 3600, "observed_at": now },
        "seven_day": { "used": 41.2, "resets_at": now + 86 * 3600, "observed_at": now },
    });
    let limits_file = status_dir.join("limits.json");
    fs::write(&limits_file, limits.to_string()).unwrap();

    let second = run_mms(home.path(), &["status"]);
    assert!(
        second.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(limits_file.is_file(), "saved limits were deleted");
    let stdout = String::from_utf8(second.stdout).unwrap();
    assert!(stdout.contains("23.5% used"), "stdout:\n{stdout}");
    assert!(stdout.contains("41.2% used"), "stdout:\n{stdout}");
}
