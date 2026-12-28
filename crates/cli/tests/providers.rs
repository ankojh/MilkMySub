//! Integration tests for MMS-029 (`connect`, `disconnect`, `use`, `status-line`).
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

// On Windows, `StatusLine` requires manual setup when wrapping an existing
// command because Git Bash and PowerShell use different shell syntax.
#[cfg(unix)]
#[test]
fn status_line_add_and_remove_preserves_settings_and_helper_stores_sample() {
    use common::{app_data, sign_in_claude};
    use serde_json::{from_str, json};
    use std::{
        fs,
        io::Write,
        process::{Command, Stdio},
        thread,
        time::Duration,
    };
    use time::OffsetDateTime;

    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "claude");
    sign_in_claude(&cli);

    let claude_dir = home.path().join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    let settings_file = claude_dir.join("settings.json");
    let original = "{\n  \"model\": \"sonnet\",\n  \"statusLine\": {\"type\": \"command\", \"command\": \"echo existing\"}\n}\n";
    fs::write(&settings_file, original).unwrap();

    // Looking must not create the helper file.
    let look = run_mms(home.path(), &["status-line"]);
    assert!(
        look.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&look.stderr)
    );
    let data = app_data(home.path());
    let helper = data.join("cli-helper/milkmysub-status-line");
    assert!(!helper.exists(), "looking created the helper file");

    let add = run_mms(home.path(), &["status-line", "add", "--yes"]);
    assert!(
        add.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(helper.is_file(), "add did not copy the helper");
    let after_add = fs::read_to_string(&settings_file).unwrap();
    assert!(after_add.contains("milkmysub-status-line"));
    assert!(after_add.contains("echo existing"));

    // Replacing the helper copy with older bytes, then running `add` again,
    // updates the copy without touching settings.json.
    fs::write(&helper, b"old-helper").unwrap();
    let update = run_mms(home.path(), &["status-line", "add"]);
    assert!(
        update.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&update.stderr)
    );
    assert!(
        fs::read(&helper).unwrap() != b"old-helper"
            && fs::read_to_string(&settings_file).unwrap() == after_add,
        "add did not replace the helper copy without changing settings"
    );

    // Connect Claude so `sign-in.json` exists for this sign-in and config folder.
    let connect = run_mms(home.path(), &["connect", "claude"]);
    assert!(
        connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&connect.stderr)
    );
    let status_dir = data.join("status-line");
    let link_file = status_dir.join("sign-in.json");
    let mut link: Value = from_str(&fs::read_to_string(&link_file).unwrap()).unwrap();
    let now = OffsetDateTime::now_utc().unix_timestamp();
    // Accept the test runner process as a session started after the sign-in link.
    link["since"] = json!(now - 3600);
    fs::write(&link_file, link.to_string()).unwrap();

    // `claude_started` ignores a parent started less than 2s before the helper.
    thread::sleep(Duration::from_secs(3));

    let sample = json!({
        "rate_limits": {
            "five_hour": { "used_percentage": 37.5, "resets_at": now + 7200 },
            "seven_day": { "used_percentage": 55.0, "resets_at": now + 3 * 86_400 },
        }
    });
    let mut child = Command::new(&helper)
        .arg(&status_dir)
        .env("HOME", home.path())
        .env_remove("CLAUDE_CONFIG_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(sample.to_string().as_bytes())
        .unwrap();
    let helper_out = child.wait_with_output().unwrap();
    assert!(helper_out.status.success());

    let limits_file = status_dir.join("limits.json");
    assert!(
        limits_file.is_file(),
        "installed helper did not store sample"
    );
    let stored: Value = from_str(&fs::read_to_string(&limits_file).unwrap()).unwrap();
    assert_eq!(stored["five_hour"]["used"], 37.5);
    assert_eq!(stored["seven_day"]["used"], 55.0);

    let remove = run_mms(home.path(), &["status-line", "remove", "--yes"]);
    assert!(
        remove.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remove.stderr)
    );
    assert_eq!(fs::read_to_string(&settings_file).unwrap(), original);
    assert!(!helper.exists(), "remove did not delete the helper copy");
}
