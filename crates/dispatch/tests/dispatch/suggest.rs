//! What Overview suggests while a limit is used up.
use super::*;
use ProviderId::{ClaudeCode, OpenCode};
use mms_dispatch::Suggestions;

const RESET: &str = "2026-01-01T09:00:00Z";
const WEEK: &str = "2026-01-08T00:00:00Z";

fn use_up(cli: &Cli, path: &str, reset: &str) {
    let usage = json!({"percentage": {"used": 100.0, "native": {"missing": "not_reported"}}});
    cli.set(
        &format!("{path}/reading/known"),
        json!({"usage": usage, "window": "exhausted"}),
    );
    cli.set(&format!("{path}/reset_at"), json!({"known": reset}));
}

struct Wait {
    _dir: TempDir,
    app: App,
    codex: Arc<Cli>,
    other: Arc<Cli>,
}

/// Codex has used up its short limit until [`RESET`]. The other one is unused,
/// except for what `change` does.
fn wait(provider: ProviderId, account: usize, change: impl Fn(&Cli)) -> Wait {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let codex = Cli::new(CODEX, 0, &clock);
    use_up(&codex, SHORT, RESET);
    let other = Cli::new(provider, account, &clock);
    change(&other);
    let app = app(dir.path(), &clock, &[&codex, &other]);
    Wait {
        _dir: dir,
        app,
        codex,
        other,
    }
}

impl Wait {
    fn look(&self) -> Suggestions {
        self.app.schedules.suggestions()
    }
    fn pass(&self, seconds: u64) {
        let wait = Duration::from_secs(seconds);
        self.app.clock.advance_timer(wait);
        self.app.clock.set_wall(self.app.clock.now().after(wait));
    }
    fn read(&self, provider: ProviderId) {
        self.app.refresher.refresh(provider).unwrap().wait();
    }
}

#[test]
fn an_available_provider_is_suggested_without_a_reading_or_a_request() {
    let wait = wait(ClaudeCode, 1, |_| ());
    let reads = (wait.codex.reads(), wait.other.reads());
    let shown = to_value(wait.look()).unwrap();
    // The whole payload: no account, label, message or folder.
    let expected = json!({
        "waiting": [{"provider": "codex", "reset": RESET, "until": "2026-01-01T06:00:00Z"}],
        "available": [{"provider": "claude_code", "reserve": 10,
            "read_at": "2026-01-01T05:50:00Z", "reset": WEEK, "until": "2026-01-01T06:00:00Z"}],
    });
    assert_eq!(shown, expected);
    fixture("suggestions-v1", &shown);
    assert_eq!((wait.codex.reads(), wait.other.reads()), reads);
    assert_eq!((wait.codex.requests(), wait.other.requests()), (0, 0));

    // Nobody waits any more.
    wait.codex.set(
        &format!("{SHORT}/reading/known"),
        json!({"usage": {"percentage": {"used": 5.0, "native": {"missing": "not_reported"}}},
            "window": "active"}),
    );
    wait.read(CODEX);
    assert_eq!(wait.look(), Suggestions::default());
}

#[test]
fn a_provider_without_confirmed_capacity_gives_way_to_the_reset() {
    let used = |path: &str| format!("{path}/reading/known/usage/percentage/used");
    let cases: Vec<(&str, String, Value)> = vec![
        ("paid", "/billing".into(), json!({"known": "mixed"})),
        ("metered", "/billing".into(), json!({"known": "metered"})),
        ("billing", "/billing".into(), json!({"known": "unknown"})),
        ("API key", "/auth".into(), json!({"known": "api_key"})),
        (
            "identity",
            "/pools/known/0/identity".into(),
            json!("unresolved"),
        ),
        ("reserve", used(WEEKLY), json!(90.0)),
        (
            "unknown limit",
            format!("{WEEKLY}/reading"),
            json!({"missing": "not_reported"}),
        ),
    ];
    for (name, path, value) in cases {
        let wait = wait(ClaudeCode, 1, |_| ());
        wait.other.set(&path, value);
        wait.read(ClaudeCode);
        let shown = wait.look();
        assert!(shown.available.is_empty(), "{name}");
        assert_eq!(shown.waiting[0].reset, Some(instant(RESET)), "{name}");
    }
}

#[test]
fn a_weekly_limit_excludes_a_provider_with_a_full_short_period() {
    let weekly = |cli: &Cli| use_up(cli, WEEKLY, WEEK);
    let shown = wait(ClaudeCode, 1, weekly).look();
    assert!(shown.available.is_empty());
    let resets: Vec<_> = shown.waiting.iter().map(|w| w.reset.unwrap()).collect();
    assert_eq!(resets, [instant(RESET), instant(WEEK)]);

    // A short reset does not end a wait for the week.
    let both = wait(ClaudeCode, 1, |cli| {
        weekly(cli);
        use_up(cli, SHORT, RESET);
    });
    assert_eq!(both.look().waiting[1].reset, Some(instant(WEEK)));
}

#[test]
fn an_exhausted_pool_excludes_every_provider_that_uses_it() {
    // OpenCode says that the same allowance is unused.
    let alias = wait(OpenCode, 0, |_| ());
    assert_eq!(alias.codex.pool(), alias.other.pool());
    let shown = alias.look();
    assert!(shown.available.is_empty());
    assert_eq!(shown.waiting.len(), 2);
    // Another subscription of the same provider does qualify.
    let own = wait(OpenCode, 1, |_| ()).look();
    assert_eq!(own.available[0].provider, OpenCode);

    // The old reading of Codex starts no wait, but still excludes the alias.
    alias.pass(601);
    alias.read(OpenCode);
    assert_eq!(alias.look(), Suggestions::default());
}

#[test]
fn a_suggestion_ends_with_its_readings() {
    let wait = wait(ClaudeCode, 1, |_| ());
    wait.pass(300);
    wait.read(CODEX);
    assert_eq!(wait.look().available.len(), 1);
    wait.pass(300);
    let shown = wait.look();
    assert!(shown.available.is_empty());
    assert_eq!(shown.waiting.len(), 1);
    // A failed reading confirms nothing either.
    *wait.other.error.lock().unwrap() = Some(AdapterError::Offline);
    wait.read(ClaudeCode);
    assert!(wait.look().available.is_empty());
    *wait.other.error.lock().unwrap() = None;
    wait.read(ClaudeCode);
    assert_eq!(wait.look().available.len(), 1);
}
