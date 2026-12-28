//! Shared helpers for CLI integration tests using a temporary home folder and `mms-fake-cli`.
#![allow(dead_code)]
use serde_json::json;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub fn app_data(home: &Path) -> PathBuf {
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
pub fn install_fake_in(dir: &Path, name: &str) -> PathBuf {
    let suffix = env::consts::EXE_SUFFIX;
    let fake = env::current_exe()
        .unwrap()
        .ancestors()
        .map(|folder| folder.join(format!("mms-fake-cli{suffix}")))
        .find(|file| file.is_file())
        .expect("run this test with cargo test --workspace");
    fs::create_dir_all(dir).unwrap();
    let cli = dir.join(format!("{name}{suffix}"));
    fs::copy(fake, &cli).unwrap();
    cli
}

pub fn install_fake(home: &Path, name: &str) -> PathBuf {
    install_fake_in(&home.join(".local/bin"), name)
}

pub fn run_mms(home: &Path, args: &[&str]) -> Output {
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

pub fn sign_in_codex(cli: &Path, email: &str, used_percent: i64) {
    fs::write(cli.with_extension("mode"), "codex-cli 0.180.0\n").unwrap();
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

pub fn sign_in_claude(cli: &Path) {
    fs::write(cli.with_extension("mode"), "2.1.358 (Claude Code)\n").unwrap();
    let auth = json!({
        "loggedIn": true,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "loginExpiresAt": "2027-01-25T09:30:00.125Z",
        "subscriptionType": "pro",
    });
    fs::write(cli.with_extension("auth"), format!("0\n{auth}")).unwrap();
}
