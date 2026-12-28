//! Integration tests for MMS-030 (`schedule`, `pause`, `resume`).
mod common;

use common::{app_data, install_fake, run_mms, sign_in_codex};
use mms_storage::Store;
use serde_json::{Value, from_slice, json};

#[test]
fn set_keeps_other_values_and_refuses_wrong_time() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "codex");
    sign_in_codex(&cli, "someone@example.com", 42);

    let connect = run_mms(home.path(), &["connect", "codex"]);
    assert!(
        connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&connect.stderr)
    );

    let initial = run_mms(
        home.path(),
        &[
            "schedule",
            "set",
            "codex",
            "--start",
            "09:00",
            "--end",
            "18:00",
            "--zone",
            "UTC",
            "--days",
            "mon-fri",
            "--break",
            "12:00-13:00",
            "--day-off",
            "2027-01-15",
            "--active-minutes",
            "180",
            "--reserve",
            "15",
            "--message",
            "morning ping",
            "--reminder",
            "on",
        ],
    );
    assert!(
        initial.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&initial.stderr)
    );

    // Changing only two options must keep all other saved values.
    let update = run_mms(
        home.path(),
        &[
            "schedule",
            "set",
            "codex",
            "--start",
            "08:30",
            "--reserve",
            "20",
        ],
    );
    assert!(
        update.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&update.stderr)
    );

    let view_out = run_mms(home.path(), &["schedule", "--json"]);
    assert!(
        view_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&view_out.stderr)
    );
    let view: Value = from_slice(&view_out.stdout).unwrap();
    let sub = &view["subscriptions"][0];
    let form = &sub["form"];
    assert_eq!(form["start"], "08:30");
    assert_eq!(form["reserve"], "20");
    assert_eq!(form["end"], "18:00");
    assert_eq!(form["zone"], "UTC");
    assert_eq!(
        form["weekdays"],
        json!([true, true, true, true, true, false, false])
    );
    assert_eq!(
        form["breaks"],
        json!([{ "start": "12:00", "end": "13:00" }])
    );
    assert_eq!(form["days_off"], json!(["2027-01-15"]));
    assert_eq!(form["active_minutes"], "180");
    assert_eq!(form["message"], "morning ping");
    assert_eq!(form["reminder"], true);
    let revision_before = sub["saved"]["revision"].as_u64().unwrap();

    // A wrong time must be refused with its option name and save nothing.
    let bad = run_mms(
        home.path(),
        &["schedule", "set", "codex", "--start", "25:99"],
    );
    assert!(
        !bad.status.success(),
        "expected refusal, stdout: {}",
        String::from_utf8_lossy(&bad.stdout)
    );
    let stderr = String::from_utf8(bad.stderr).unwrap();
    assert!(stderr.contains("--start"), "stderr:\n{stderr}");

    let after_bad = run_mms(home.path(), &["schedule", "--json"]);
    assert!(after_bad.status.success());
    let view_after: Value = from_slice(&after_bad.stdout).unwrap();
    assert_eq!(
        view_after["subscriptions"][0]["saved"]["revision"].as_u64(),
        Some(revision_before)
    );
    assert_eq!(view_after["subscriptions"][0]["form"]["start"], "08:30");
}

#[test]
fn preview_saves_nothing() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "codex");
    sign_in_codex(&cli, "someone@example.com", 42);

    let connect = run_mms(home.path(), &["connect", "codex"]);
    assert!(
        connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&connect.stderr)
    );

    let preview = run_mms(
        home.path(),
        &[
            "schedule",
            "preview",
            "codex",
            "--start",
            "09:00",
            "--end",
            "18:00",
            "--zone",
            "UTC",
            "--days",
            "mon-sun",
            "--active-minutes",
            "180",
            "--json",
        ],
    );
    assert!(
        preview.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let payload: Value = from_slice(&preview.stdout).unwrap();
    assert!(!payload["days"].as_array().unwrap().is_empty());
    assert!(payload["check"].is_object());

    let view_out = run_mms(home.path(), &["schedule", "--json"]);
    assert!(view_out.status.success());
    let view: Value = from_slice(&view_out.stdout).unwrap();
    assert!(view["subscriptions"][0]["saved"].is_null());

    let store = Store::open(&app_data(home.path())).unwrap();
    assert!(store.plans().unwrap().is_empty());
}

#[test]
fn pause_persists_in_store_and_schedule_json() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "codex");
    sign_in_codex(&cli, "someone@example.com", 42);

    let connect = run_mms(home.path(), &["connect", "codex"]);
    assert!(
        connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&connect.stderr)
    );

    let saved = run_mms(
        home.path(),
        &[
            "schedule",
            "set",
            "codex",
            "--start",
            "09:00",
            "--end",
            "18:00",
            "--zone",
            "UTC",
            "--days",
            "mon-sun",
            "--active-minutes",
            "180",
        ],
    );
    assert!(
        saved.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&saved.stderr)
    );

    // Scheduling starts paused by default, so resume first to observe `pause` changing it.
    let resume = run_mms(home.path(), &["resume"]);
    assert!(
        resume.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&resume.stderr)
    );
    assert!(
        Store::open(&app_data(home.path()))
            .unwrap()
            .preferences()
            .unwrap()
            .scheduling
    );

    let before_pause = run_mms(home.path(), &["schedule", "--json"]);
    assert!(before_pause.status.success());
    let view_resumed: Value = from_slice(&before_pause.stdout).unwrap();
    let changeable_resumed =
        view_resumed["subscriptions"][0]["saved"]["preview"]["check"]["changeable"]
            .as_array()
            .unwrap();
    assert!(
        !changeable_resumed
            .iter()
            .any(|item| item["reason"] == "Scheduling is paused."),
        "unexpected pause reason after resume: {changeable_resumed:?}"
    );

    let pause = run_mms(home.path(), &["pause"]);
    assert!(
        pause.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&pause.stderr)
    );

    // A fresh process must read the saved pause in both `schedule --json` and the store.
    let after_pause = run_mms(home.path(), &["schedule", "--json"]);
    assert!(
        after_pause.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&after_pause.stderr)
    );
    let view_paused: Value = from_slice(&after_pause.stdout).unwrap();
    let changeable_paused =
        view_paused["subscriptions"][0]["saved"]["preview"]["check"]["changeable"]
            .as_array()
            .unwrap();
    assert!(
        changeable_paused
            .iter()
            .any(|item| item["reason"] == "Scheduling is paused."),
        "expected pause reason after pause: {changeable_paused:?}"
    );
    assert!(
        !Store::open(&app_data(home.path()))
            .unwrap()
            .preferences()
            .unwrap()
            .scheduling
    );
}
