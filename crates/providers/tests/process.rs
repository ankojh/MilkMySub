//! Running CLIs: limits, cancellation, process trees and isolation.
mod common;
use common::{Home, starts};
use mms_domain::{
    JobPermission, Permission,
    ProviderId::{ClaudeCode, Codex, OpenCode},
};
use mms_providers::{
    Call, Diagnostic, Executable, Operation, Outcome, Output, RunError, Session, run,
};
use std::{
    ffi::OsString,
    fs,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};

const LONG: Duration = Duration::from_secs(20);
const SECRET: &str = "sk-test-secret-5f1c";

fn setup() -> (Home, Executable) {
    let home = Home::new();
    home.install(".local/bin/codex");
    let executable = home.catalog().executable(Codex).unwrap();
    (home, executable)
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(Into::into).collect()
}

fn go(
    executable: &Executable,
    list: &[&str],
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> (Result<Output, RunError>, Diagnostic) {
    let call = Call {
        operation: Operation::Version,
        args: &args(list),
        input: b"line one\nline \"two\"",
        timeout,
        max_output: 100_000,
    };
    run(executable, &call, cancelled)
}

/// The heartbeat must have started, and must not continue.
fn assert_stopped(heartbeat: &Path) {
    let before = fs::metadata(heartbeat).unwrap().len();
    assert!(before > 0);
    sleep(Duration::from_millis(300));
    assert_eq!(fs::metadata(heartbeat).unwrap().len(), before);
}

#[test]
fn arguments_and_input_arrive_untouched_in_a_clean_environment() {
    let (home, executable) = setup();
    let marker = home.path.join("injected");
    let touch = format!(
        "$(touch '{0}'); touch \"{0}\" & echo > {0}",
        marker.display()
    );
    let message = [
        "report",
        "it's \"quoted\" \\\" \\",
        "a; b && c || d | e > f < g ^ h",
        "line\nbreak\r\n%PATH% $HOME `id` !x!",
        &touch,
        "",
        "--flag=\u{738b}",
    ];
    let (result, diagnostic) = go(&executable, &message, LONG, &|| false);
    let output = result.unwrap();
    assert_eq!(diagnostic.outcome, Outcome::Succeeded);
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], format!("{:?}", &message[1..]));
    assert_eq!(lines[1], format!("{:?}", "line one\nline \"two\""));
    assert_eq!(lines[2], "0", "the working folder is empty");
    // Cargo sets this for the test. An unlisted variable must not get through.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    assert!(!lines[3].contains("CARGO"), "{}", lines[3]);
    assert!(lines[3].contains("PATH"));
    assert!(!marker.exists());
    assert_eq!(starts(executable.resolved()), 1);
}

#[test]
fn a_start_is_refused_before_the_cli_runs_unless_that_provider_is_cleared() {
    let home = Home::new();
    let report = args(&["report"]);
    let call = Call {
        operation: Operation::Start,
        args: &report,
        input: b"hello",
        timeout: LONG,
        max_output: 100_000,
    };
    for (provider, name, other) in [
        (Codex, "codex", ClaudeCode),
        (ClaudeCode, "claude", OpenCode),
        (OpenCode, "opencode", Codex),
    ] {
        let cli = home.install(&format!(".local/bin/{name}"));
        let shipped = home.catalog().executable(provider).unwrap();
        let wrong = shipped.clone().with_permission(Permission::fake(other));
        for locked in [&shipped, &wrong] {
            let (result, diagnostic) = run(locked, &call, &|| false);
            let refused = RunError {
                outcome: Outcome::NotCleared,
                started: false,
            };
            assert_eq!(result.unwrap_err(), refused);
            assert_eq!(diagnostic.outcome, Outcome::NotCleared);
            assert!(Session::start(locked, Operation::Start, &report, 1000).is_none());
        }
        assert_eq!(starts(&cli), 0, "{name}");

        let cleared = shipped.clone().with_permission(Permission::fake(provider));
        assert!(run(&cleared, &call, &|| false).0.is_ok());
        assert_eq!(starts(&cli), 1, "{name}");

        // A queued task needs both permissions, for this provider.
        let job = Call {
            operation: Operation::Job,
            ..call
        };
        let both = |start, job| {
            let cleared = shipped.clone().with_permission(Permission::fake(start));
            cleared.with_job_permission(JobPermission::fake(job))
        };
        let only = shipped
            .clone()
            .with_job_permission(JobPermission::fake(provider));
        for locked in [&shipped, &cleared, &only, &both(provider, other)] {
            let refused = run(locked, &job, &|| false).0.unwrap_err();
            assert_eq!(refused.outcome, Outcome::NotCleared);
        }
        assert_eq!(starts(&cli), 1, "{name}");
        assert!(run(&both(provider, provider), &job, &|| false).0.is_ok());
        assert_eq!(starts(&cli), 2, "{name}");
    }
}

#[test]
fn limits_and_cancellation_end_the_whole_tree() {
    let (home, executable) = setup();
    let beat = |name: &str| home.path.join(name);
    for name in ["timeout", "cancel"] {
        let file = beat(name);
        let mode = ["tree", file.to_str().unwrap()];
        let began = Instant::now();
        let started = || fs::metadata(&file).is_ok_and(|m| m.len() > 3);
        let (timeout, expected) = if name == "timeout" {
            (Duration::from_secs(3), Outcome::TimedOut)
        } else {
            (LONG, Outcome::Cancelled)
        };
        let cancelled = || name == "cancel" && started();
        let (result, diagnostic) = go(&executable, &mode, timeout, &cancelled);
        assert!(began.elapsed() < Duration::from_secs(10));
        let error = result.unwrap_err();
        assert_eq!((error.outcome, error.started), (expected, true));
        assert_eq!(diagnostic.outcome, expected);
        assert_stopped(&file);
    }
    let (result, _) = go(&executable, &["flood"], LONG, &|| false);
    assert_eq!(result.unwrap_err().outcome, Outcome::TooMuchOutput);
}

#[test]
fn a_child_left_behind_is_stopped_and_the_answer_kept() {
    let (home, executable) = setup();
    let file = home.path.join("orphan");
    let mode = ["orphan", file.to_str().unwrap()];
    let began = Instant::now();
    let output = go(&executable, &mode, LONG, &|| false).0.unwrap();
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(
        (output.code, output.stdout.trim_ascii()),
        (Some(0), &b"done"[..])
    );
    assert_stopped(&file);
}

#[test]
fn a_run_that_never_started_says_so() {
    let (_home, executable) = setup();
    let error = go(&executable, &["hang"], LONG, &|| true).0.unwrap_err();
    assert_eq!((error.outcome, error.started), (Outcome::Cancelled, false));
    assert_eq!(starts(executable.resolved()), 0);
    fs::remove_file(executable.resolved()).unwrap();
    let error = go(&executable, &["hang"], LONG, &|| false).0.unwrap_err();
    assert_eq!(
        (error.outcome, error.started),
        (Outcome::Unavailable, false)
    );
}

#[test]
fn secrets_stay_out_of_everything_printable() {
    let (_home, executable) = setup();
    let (result, diagnostic) = go(&executable, &["fail", SECRET], LONG, &|| false);
    let output = result.unwrap();
    assert_eq!(
        (output.code, diagnostic.outcome),
        (Some(3), Outcome::Failed)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains(SECRET));
    let printed = format!("{output:?} {diagnostic:?}");
    assert!(!printed.contains(SECRET), "{printed}");
    let malformed = go(&executable, &["malformed"], LONG, &|| false).0.unwrap();
    assert_eq!(malformed.stdout, [0xff, 0xfe, b'\n']);
}

fn session(executable: &Executable) -> Session {
    Session::start(executable, Operation::Version, &args(&["frames"]), 1000).unwrap()
}

#[test]
fn a_session_exchanges_lines_until_something_goes_wrong() {
    let (home, executable) = setup();
    let mut open = session(&executable);
    for text in ["one", "two \"quoted\" ; & 王"] {
        open.send(text.as_bytes()).unwrap();
        let reply = open.receive(LONG, &|| false).unwrap();
        assert_eq!(String::from_utf8(reply).unwrap(), format!("got {text}"));
    }
    assert_eq!(open.send(b"two\nlines"), Err(Outcome::Malformed));
    assert_eq!(open.diagnostic().outcome, Outcome::Succeeded);
    drop(open);

    let short = Duration::from_millis(200);
    for (text, timeout, cancel, expected) in [
        ("partial", LONG, false, Outcome::Malformed),
        ("long", LONG, false, Outcome::TooMuchOutput),
        ("silent", short, false, Outcome::TimedOut),
        ("silent", LONG, true, Outcome::Cancelled),
    ] {
        let mut open = session(&executable);
        open.send(text.as_bytes()).unwrap();
        assert_eq!(open.receive(timeout, &|| cancel), Err(expected));
        assert_eq!(open.send(b"more"), Err(expected), "the session has ended");
        assert_eq!(open.diagnostic().outcome, expected);
    }

    let file = home.path.join("session");
    let tree = args(&["tree", file.to_str().unwrap()]);
    let open = Session::start(&executable, Operation::Version, &tree, 1000).unwrap();
    let began = Instant::now();
    while !file.exists() && began.elapsed() < LONG {
        sleep(Duration::from_millis(10));
    }
    drop(open);
    assert_stopped(&file);
}
