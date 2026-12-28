//! Runs the real `mms` binary in a temporary home folder with `mms-fake-cli`.
use mms_domain::ProviderId;
use mms_providers::StatusLine;
use mms_storage::Store;
use serde_json::{Value, from_slice, from_str, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use time::OffsetDateTime;

fn app_data(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library/Application Support/com.ankojh.milkmysub")
    }
    #[cfg(windows)]
    {
        home.join("AppData/Roaming/com.ankojh.milkmysub")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        home.join(".local/share/com.ankojh.milkmysub")
    }
}

/// Built by `cargo test --workspace` with the providers crate.
fn install_fake(home: &Path, name: &str) -> PathBuf {
    let suffix = env::consts::EXE_SUFFIX;
    let fake = env::current_exe()
        .unwrap()
        .ancestors()
        .map(|folder| folder.join(format!("mms-fake-cli{suffix}")))
        .find(|file| file.is_file())
        .expect("run this test with cargo test --workspace");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join(format!("{name}{suffix}"));
    fs::copy(fake, &cli).unwrap();
    cli
}

fn run_mms(home: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mms"));
    cmd.args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .env("PATH", home.join(".local/bin"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME");
    cmd.output().unwrap()
}

fn sign_in_codex(cli: &Path, email: &str, used_percent: i64) {
    let signed_in = json!({
        "account": {
            "type": "chatgpt",
            "email": email,
            "planType": "plus",
            "workspaceName": null,
        },
        "requiresOpenaiAuth": true,
        "userId": "user-private",
        "workspaceRouting": { "chatgptAccountId": "acct-private" },
    });
    let limits = json!({
        "accountId": "acct-private",
        "rateLimits": {
            "limitId": "codex",
            "limitName": null,
            "secondary": null,
            "credits": { "hasCredits": false, "unlimited": false },
            "primary": { "usedPercent": used_percent, "windowDurationMins": 300, "resetsAt": null },
        },
    });
    let answer = |result| json!([[{ "id": "$id", "result": result }]]);
    let script = json!([{
        "account/read": answer(signed_in),
        "account/rateLimits/read": answer(limits),
    }]);
    fs::write(cli.with_extension("server"), script.to_string()).unwrap();
}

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
    fs::write(cli.with_extension("mode"), "2.1.358 (Claude Code)\n").unwrap();
    let auth = json!({
        "loggedIn": true,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "loginExpiresAt": "2027-01-25T09:30:00.125Z",
        "subscriptionType": "pro",
    });
    fs::write(cli.with_extension("auth"), format!("0\n{auth}")).unwrap();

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
