//! The helper as a real process, run by shells and by a fake Claude Code.
use mms_providers::{Answer, Catalog, Change, Claude, NoLimits, Search, StatusLine, SystemClock};
use serde_json::{Value, json};
use std::{
    env::consts::EXE_SUFFIX,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

const HELPER: &str = env!("CARGO_BIN_EXE_milkmysub-status-line");
/// The user's own command. It needs the input and has a comment at the end.
#[cfg(unix)]
const OLD: &str = r#"printf '\033[1m%s\033[0m  %s' "it's" "$(grep -o 'Model [A-Z]')" # "end""#;
#[cfg(unix)]
const OLD_TEXT: &str = "\u{1b}[1mit's\u{1b}[0m  Model X";

struct Computer {
    _dir: TempDir,
    home: PathBuf,
    cli: PathBuf,
    claude: Claude,
}

fn sent(input: &Value, command: &mut Command) -> Child {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // Not every command reads it.
    let _ = stdin.write_all(input.to_string().as_bytes());
    child
}

fn session(used: f64) -> Value {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    json!({
        "model": { "display_name": "Model X" },
        "session_id": "private-session",
        "transcript_path": "/private/transcript.jsonl",
        "workspace": { "current_dir": "/private/work" },
        "rate_limits": {
            "five_hour": { "used_percentage": used, "resets_at": now.as_secs() + 3600 },
            "seven_day": { "used_percentage": 40, "resets_at": now.as_secs() + 86_400 },
        },
    })
}

impl Computer {
    fn new(folder: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dunce(dir.path()).join(folder);
        let cli = home.join(format!(".local/bin/claude{EXE_SUFFIX}"));
        fs::create_dir_all(cli.parent().unwrap()).unwrap();
        // Built by `cargo test --workspace` with the providers crate.
        let fake = Path::new(HELPER)
            .ancestors()
            .chain(std::env::current_exe().unwrap().ancestors())
            .map(|folder| folder.join(format!("mms-fake-cli{EXE_SUFFIX}")))
            .find(|file| file.is_file())
            .expect("run this test with cargo test --workspace");
        // Copied by another process, see `common::install` in the providers.
        if cfg!(unix) {
            let copied = Command::new("cp").arg(fake).arg(&cli).status();
            assert!(copied.unwrap().success());
        } else {
            fs::copy(fake, &cli).unwrap();
        }
        let answer = json!({
            "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
            "loginExpiresAt": "2027-01-25T09:30:00.125Z",
        });
        fs::write(cli.with_extension("auth"), format!("0\n{answer}")).unwrap();
        let line = StatusLine::new(
            &home.join(".claude"),
            &home.join("managed"),
            Some(Path::new(HELPER)),
            &home.join("data"),
        );
        let catalog = Arc::new(Catalog::new(Search::in_home(&home)));
        let claude = Claude::new(catalog, Arc::new(SystemClock), line);
        Self {
            _dir: dir,
            home,
            cli,
            claude,
        }
    }

    fn check(&self) -> (Value, Option<NoLimits>) {
        match self.claude.check().answer {
            Answer::Read {
                snapshot,
                limits_problem,
            } => {
                let snapshot = serde_json::to_value(snapshot).unwrap();
                (snapshot["pools"].clone(), limits_problem)
            }
            other => panic!("{other:?}"),
        }
    }

    /// Only this home and the program folders, as in a session of its own.
    fn clean(&self, command: &mut Command) {
        for name in ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"] {
            command.env_remove(name);
        }
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
        ] {
            command.env_remove(name);
        }
        command
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home);
    }

    /// A Claude Code that shows its status line after two and a half seconds.
    fn claude(&self, shell: &[&str], command: &str) -> Command {
        let mut claude = Command::new(&self.cli);
        claude.args(["session", "2500"]).args(shell).arg(command);
        self.clean(&mut claude);
        claude
    }

    fn limits(&self) -> PathBuf {
        self.home.join("data/status-line/limits.json")
    }
}

fn dunce(path: &Path) -> PathBuf {
    let path = fs::canonicalize(path).unwrap();
    // Short names and the verbatim prefix would not match a shell's path.
    let text = path.to_str().unwrap();
    text.strip_prefix(r"\\?\").unwrap_or(text).into()
}

fn silent(output: &Output) -> bool {
    output.status.code() == Some(0) && output.stdout.is_empty() && output.stderr.is_empty()
}

#[cfg(unix)]
#[test]
fn the_users_own_status_line_stays_and_only_new_sessions_add_limits() {
    let computer = Computer::new("Zoë's & 王 (home)");
    let settings = computer.home.join(".claude/settings.json");
    fs::create_dir(computer.home.join(".claude")).unwrap();
    let own = json!({ "statusLine": { "type": "command", "command": OLD } });
    fs::write(&settings, own.to_string()).unwrap();
    let line = computer.claude.status_line();
    let setup = line.change(Change::Add, line.look().shown).unwrap();
    let command = setup.current.unwrap();
    let sh = ["sh", "-c"];
    let shows_own = |child: Child| {
        let output = child.wait_with_output().unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), OLD_TEXT);
        assert!(output.status.success());
    };

    // Open since before the app saw the sign-in: whose limits is not known.
    let old = sent(&session(90.0), &mut computer.claude(&sh, &command));
    sleep(Duration::from_millis(1100));
    assert_eq!(computer.check().1, Some(NoLimits::Waiting));
    sleep(Duration::from_millis(2100));
    // New, but with another credential.
    let mut with_key = computer.claude(&sh, &command);
    let key = sent(&session(80.0), with_key.env("ANTHROPIC_API_KEY", "made-up"));
    // New, but with another configuration folder.
    let mut elsewhere = computer.claude(&sh, &command);
    let other = sent(&session(70.0), elsewhere.env("CLAUDE_CONFIG_DIR", "/tmp"));
    for child in [old, key, other] {
        shows_own(child);
    }
    assert!(!computer.limits().exists());

    shows_own(sent(&session(25.0), &mut computer.claude(&sh, &command)));
    let stored = fs::read_to_string(computer.limits()).unwrap();
    assert!(!stored.contains("private") && !stored.contains("Model"));
    let (pools, problem) = computer.check();
    assert_eq!(problem, None);
    let meters = &pools["known"][0]["meters"]["known"];
    assert_eq!(
        meters[0]["reading"]["known"]["usage"]["percentage"]["used"],
        25.0
    );
    assert_eq!(
        meters[1]["reading"]["known"]["usage"]["percentage"]["used"],
        40.0
    );
}

#[cfg(unix)]
#[test]
fn the_users_own_status_line_survives_a_broken_helper() {
    let computer = Computer::new("home");
    let own = json!({ "statusLine": { "type": "command", "command": OLD } });
    fs::create_dir(computer.home.join(".claude")).unwrap();
    fs::write(computer.home.join(".claude/settings.json"), own.to_string()).unwrap();
    let command = computer.claude.status_line().look().with_helper.unwrap();
    let broken = [
        command.clone(),
        command.replace(HELPER, "/nowhere/milkmysub-status-line"),
        command.replace(HELPER, "/dev/null"),
        command.replace(HELPER, "/bin/false"),
        // It ignores its input and is noisy.
        command.replace(HELPER, "/bin/ls"),
    ];
    for shell in ["sh", "bash"] {
        for command in &broken {
            let mut run = Command::new(shell);
            computer.clean(run.arg("-c").arg(command));
            let output = sent(&session(1.0), &mut run).wait_with_output().unwrap();
            assert_eq!(String::from_utf8(output.stdout).unwrap(), OLD_TEXT);
            assert!(output.stderr.is_empty() && output.status.success());
        }
    }
    // The exit code of the user's command decides whether it is shown.
    let failing = command.replace(OLD, "echo no; exit 3");
    let mut run = Command::new("sh");
    let output = sent(&session(1.0), run.arg("-c").arg(failing));
    assert_eq!(output.wait_with_output().unwrap().status.code(), Some(3));
}

#[test]
fn the_helper_is_silent_and_never_waits_long() {
    let computer = Computer::new("home");
    let data = computer.home.join("data");
    for (args, input) in [
        (vec![], json!({})),
        (vec![data.as_path()], json!({ "rate_limits": 5 })),
        (vec![data.as_path()], session(1.0)),
        (vec![Path::new("relative")], session(1.0)),
    ] {
        let mut helper = Command::new(HELPER);
        computer.clean(helper.args(args));
        let output = sent(&input, &mut helper).wait_with_output().unwrap();
        assert!(silent(&output));
    }
    assert!(!data.exists());

    // An input that never ends. With a link, so that it is read at all.
    let line = computer.claude.status_line();
    let command = line.look().with_helper.unwrap();
    let settings = json!({ "statusLine": { "type": "command", "command": command } });
    fs::create_dir(computer.home.join(".claude")).unwrap();
    fs::write(
        computer.home.join(".claude/settings.json"),
        settings.to_string(),
    )
    .unwrap();
    assert_eq!(computer.check().1, Some(NoLimits::Waiting));
    let mut helper = Command::new(HELPER);
    computer.clean(helper.arg(data.join("status-line")));
    let began = Instant::now();
    let mut child = helper
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let open = child.stdin.take();
    assert!(child.wait().unwrap().success());
    assert!(began.elapsed() < Duration::from_secs(5));
    drop(open);
}

/// One command text for both shells that Claude Code may use there.
#[cfg(windows)]
#[test]
fn git_bash_and_powershell_both_run_the_command() {
    let bash = r"C:\Program Files\Git\bin\bash.exe";
    for shell in [&["powershell", "-NoProfile", "-Command"][..], &[bash, "-c"]] {
        let computer = Computer::new("home");
        let line = computer.claude.status_line();
        let setup = line.look();
        assert!(setup.can_add, "{:?} {:?}", setup.problem, setup.with_helper);
        let command = line.change(Change::Add, setup.shown).unwrap().current;
        assert_eq!(computer.check().1, Some(NoLimits::Waiting));
        sleep(Duration::from_millis(2100));
        let mut claude = computer.claude(shell, &command.unwrap());
        let output = sent(&session(25.0), &mut claude).wait_with_output();
        assert!(silent(&output.unwrap()), "{shell:?}");
        assert_eq!(computer.check().1, None, "{shell:?}");
        assert!(computer.limits().exists());
    }
}
