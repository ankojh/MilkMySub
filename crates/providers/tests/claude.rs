//! Reading Claude Code through a fake CLI, via `/usage` and status line fallback.
mod common;
use common::{Home, starts};
use mms_domain::{
    Auth, Billing, Field, Freshness, Identity, Meter, Missing, Period, ProviderId, Rule, Snapshot,
    Source, UtcInstant, Window,
    adapter::{Adapter, AdapterError},
    testing::FakeClock,
};
use mms_providers::{Answer, Change, Checked, Claude, Evidence, NoLimits, StatusLine, Unusable};
use serde_json::{Value, from_str, json, to_string, to_value};
use std::{fs, path::PathBuf, sync::Arc};

const TESTED: &str = "2.1.358";
const NOW: i64 = 1_798_279_200; // 2026-12-26T10:00:00Z
const HOUR: i64 = 60 * 60;

struct Fake {
    home: Home,
    cli: PathBuf,
    clock: Arc<FakeClock>,
    claude: Claude,
}

fn at(unix: i64) -> UtcInstant {
    let at = time::OffsetDateTime::from_unix_timestamp(unix).unwrap();
    let text = at.format(&time::format_description::well_known::Rfc3339);
    UtcInstant::try_from(text.unwrap()).unwrap()
}

impl Fake {
    fn new(version: &str) -> Self {
        let home = Home::new();
        let cli = home.install(".local/bin/claude");
        fs::write(
            cli.with_extension("mode"),
            format!("{version} (Claude Code)\n"),
        )
        .unwrap();
        // Setup only checks that the helper exists. Without spaces in its
        // path, so that Windows can set it up too.
        let helper = cli.with_file_name("milkmysub-status-line");
        fs::write(&helper, "").unwrap();
        let clock = Arc::new(FakeClock::new(at(NOW)));
        let line = StatusLine::new(
            &home.path.join(".claude"),
            &home.path.join("managed"),
            Some(&helper),
            &home.path.join("data"),
        );
        let claude = Claude::new(Arc::new(home.catalog()), clock.clone(), line);
        Self {
            home,
            cli,
            clock,
            claude,
        }
    }

    /// Signed in, with the helper in the settings and one check done.
    fn ready(version: &str) -> Self {
        let fake = Self::new(version);
        fake.answer(0, subscription("a"));
        let command = fake.claude.status_line().look().with_helper.unwrap();
        fs::create_dir(fake.home.path.join(".claude")).unwrap();
        fake.settings(&json!({ "statusLine": { "type": "command", "command": command } }));
        assert_eq!(fake.problem(), Some(NoLimits::Waiting));
        fake
    }

    fn settings(&self, value: &Value) {
        let file = self.home.path.join(".claude/settings.json");
        fs::write(file, value.to_string()).unwrap();
    }

    fn answer(&self, code: i32, answer: Value) {
        let text = format!("{code}\n{answer}");
        fs::write(self.cli.with_extension("auth"), text).unwrap();
    }

    fn usage(&self, code: i32, answer: Value) {
        let text = format!("{code}\n{answer}");
        fs::write(self.cli.with_extension("usage"), text).unwrap();
    }

    fn usage_calls(&self) -> Vec<Value> {
        fs::read_to_string(self.cli.with_extension("usage_calls"))
            .unwrap_or_default()
            .lines()
            .map(|line| from_str(line).unwrap())
            .collect()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.path.join("data/status-line").join(name)
    }

    /// What the helper would write for the current sign-in.
    fn sample(&self, five_hour: Value, seven_day: Value) {
        let link: Value =
            from_str(&fs::read_to_string(self.file("sign-in.json")).unwrap()).unwrap();
        let limits = json!({ "link": link, "five_hour": five_hour, "seven_day": seven_day });
        fs::write(self.file("limits.json"), limits.to_string()).unwrap();
    }

    fn both(&self) {
        self.sample(sample(23.5, NOW + 2 * HOUR), sample(41.2, NOW + 86 * HOUR));
    }

    fn read(&self) -> (Snapshot, Option<NoLimits>) {
        match self.claude.check().answer {
            Answer::Read {
                snapshot,
                limits_problem,
            } => (*snapshot, limits_problem),
            other => panic!("{other:?}"),
        }
    }

    fn problem(&self) -> Option<NoLimits> {
        self.read().1
    }

    fn kept(&self) -> usize {
        fs::read_dir(self.home.path.join("data/status-line")).map_or(0, |all| all.count())
    }
}

fn sample(used: f64, resets_at: i64) -> Value {
    json!({ "used": used, "resets_at": resets_at, "observed_at": NOW })
}

/// Sign-in fields as in Claude Code's CLI reference. The plan is not documented
/// there, and the address and organization are made up, to test that they are
/// ignored. Two accounts can share all of these, so only the end date differs.
fn subscription(sign_in: &str) -> Value {
    let expires = if sign_in == "a" { "125" } else { "126" };
    json!({
        "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
        "loginExpiresAt": format!("2027-01-25T09:30:00.{expires}Z"),
        "email": "someone@private.example", "orgId": "org-private", "orgName": "Private Org",
        "subscriptionType": "pro",
        "configDirectory": "/home/private/.claude", "projectsDirectory": "/home/private/p",
    })
}

fn usage_payload(sign_in: &str, result: &str) -> Value {
    let expires = if sign_in == "a" { "125" } else { "126" };
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "num_turns": 0,
        "duration_api_ms": 0,
        "total_cost_usd": 0,
        "local_command": "usage",
        "credential_expires_at": format!("2027-01-25T09:30:00.{expires}Z"),
        "result": result,
    })
}

fn meters(snapshot: &Snapshot) -> &[Meter] {
    match &snapshot.pools {
        Field::Known(pools) => match &pools[0].meters {
            Field::Known(meters) => meters,
            Field::Missing(_) => &[],
        },
        Field::Missing(_) => &[],
    }
}

fn known<T: serde::Serialize>(field: &Field<T>) -> Value {
    match field {
        Field::Known(value) => to_value(value).unwrap(),
        Field::Missing(_) => Value::Null,
    }
}

#[test]
fn usage_command_reads_both_limits_across_new_year_and_drops_changed_lines() {
    let fake = Fake::new(TESTED);
    fake.clock
        .set_wall(UtcInstant::try_from("2026-12-27T10:00:00Z".to_owned()).unwrap());
    fake.answer(0, subscription("a"));
    fs::write(
        fake.cli.with_extension("usage_err"),
        "Warning: sign-in check notice on stderr\n",
    )
    .unwrap();
    let body = "\
You are currently using your subscription to power your Claude Code usage

Current session: 19% used · 1h 22m of 5h · resets Dec 28, 7:30am (UTC)
Current week (all models): 69% used · day 6 of 7 · resets Dec 29, 5am (UTC)

What's contributing to your usage?
Current session: 99% used · resets Dec 28, 9am (UTC)
";
    fake.usage(0, usage_payload("a", body));

    let (snapshot, problem) = fake.read();
    assert_eq!(problem, None);
    let [short, weekly] = meters(&snapshot) else {
        panic!("two meters expected");
    };
    assert_eq!(short.source, Field::Known(Source::Cli));
    assert_eq!(weekly.source, Field::Known(Source::Cli));
    assert_eq!(short.freshness, Freshness::Fresh);
    assert_eq!(weekly.freshness, Freshness::Fresh);
    assert_eq!(short.window(), Window::Unknown);
    assert_eq!(weekly.window(), Window::Unknown);
    assert_eq!(
        known(&short.reading)["usage"]["percentage"]["used"],
        json!(19.0)
    );
    assert_eq!(known(&short.reset_at), json!("2026-12-28T07:30:00Z"));
    assert_eq!(
        known(&weekly.reading)["usage"]["percentage"]["used"],
        json!(69.0)
    );
    assert_eq!(known(&weekly.reset_at), json!("2026-12-29T05:00:00Z"));
    assert!(!fake.home.path.join(".claude").exists());
    assert!(!fake.cli.with_extension("sent").exists());
    let calls = fake.usage_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["tz"], json!("UTC"));
    assert_eq!(calls[0]["files"], json!(0));

    // Across New Year, with lines reversed.
    fake.clock
        .set_wall(UtcInstant::try_from("2026-12-31T22:00:00Z".to_owned()).unwrap());
    let new_year = "\
Current week (all models): 40% used · day 2 of 7 · resets Jan 5, 5am (UTC)
Current session: 12% used · 30m of 5h · resets Jan 1, 2:30am (UTC)
";
    fake.usage(0, usage_payload("a", new_year));
    let (snapshot, problem) = fake.read();
    assert_eq!(problem, None);
    let [short, weekly] = meters(&snapshot) else {
        panic!("two meters expected");
    };
    assert_eq!(known(&short.reset_at), json!("2027-01-01T02:30:00Z"));
    assert_eq!(known(&weekly.reset_at), json!("2027-01-05T05:00:00Z"));

    // A changed line drops only that limit (wrong zone on session, weekly stays).
    let changed_session = "\
Current session: 12% used · 30m of 5h · resets Jan 1, 2:30am (PST)
Current week (all models): 40% used · day 2 of 7 · resets Jan 5, 5am (UTC)
";
    fake.usage(0, usage_payload("a", changed_session));
    let (snapshot, problem) = fake.read();
    assert_eq!(problem, None);
    let [only] = meters(&snapshot) else {
        panic!("one meter expected");
    };
    assert_eq!(only.period, Field::Known(Period::Weekly));
    assert_eq!(known(&only.reset_at), json!("2027-01-05T05:00:00Z"));

    // Changed weekly line drops only weekly; session stays.
    let changed_weekly = "\
Current session: 12% used · 30m of 5h · resets Jan 1, 2:30am (UTC)
Current week (all models): about half · resets soon
";
    fake.usage(0, usage_payload("a", changed_weekly));
    let (snapshot, problem) = fake.read();
    assert_eq!(problem, None);
    let [only] = meters(&snapshot) else {
        panic!("one meter expected");
    };
    assert_eq!(only.period, Field::Known(Period::Short));
    assert_eq!(known(&only.reset_at), json!("2027-01-01T02:30:00Z"));
}

#[test]
fn a_cli_older_than_2_1_358_is_never_started_with_p() {
    for version in ["2.1.357", "2.1.358-rc.1"] {
        let fake = Fake::new(version);
        fake.answer(0, subscription("a"));
        fake.usage(
            0,
            usage_payload(
                "a",
                "Current session: 19% used · resets Dec 26, 2pm (UTC)\n",
            ),
        );
        let (snapshot, problem) = fake.read();
        assert_eq!(problem, Some(NoLimits::OlderCli), "{version}");
        assert!(meters(&snapshot).is_empty(), "{version}");
        // Only `--version` and `auth status --json` ran; never `-p`.
        assert_eq!(starts(&fake.cli), 2, "{version}");
        assert!(fake.usage_calls().is_empty(), "{version}");
        assert!(!fake.cli.with_extension("sent").exists(), "{version}");
        assert!(!fake.claude.capabilities().refresh, "{version}");
    }
}

#[test]
fn recorded_answers_read_as_documented() {
    let text = include_str!("../../../fixtures/providers/claude-code.json");
    let fixture: Value = from_str(text).unwrap();
    for (name, case) in fixture["cases"].as_object().unwrap() {
        let fake = Fake::ready(TESTED);
        let line = case.get("status_line");
        if let Some(input) = line {
            let window = |name: &str| {
                let window = &input["rate_limits"][name];
                let used = window["used_percentage"].as_f64();
                used.map_or(Value::Null, |used| {
                    sample(used, window["resets_at"].as_i64().unwrap())
                })
            };
            fake.sample(window("five_hour"), window("seven_day"));
        } else {
            let code = case["exit_code"].as_i64().unwrap();
            fake.answer(code as i32, case["account"].clone());
        }
        let (snapshot, _) = fake.read();
        let all: Vec<Value> = meters(&snapshot)
            .iter()
            .map(|meter| {
                json!({
                    "used": known(&meter.reading)["usage"]["percentage"]["used"],
                    "duration_seconds": known(&meter.duration_seconds),
                    "reset_at": known(&meter.reset_at),
                })
            })
            .collect();
        let signed_out = snapshot.pools == Field::Missing(Missing::SignedOut);
        let read = json!({
            // The status line does not say how the user is signed in.
            "auth": line.map_or(known(&snapshot.auth), |_| Value::Null),
            "billing": known(&snapshot.billing),
            "meters": all,
            "error": signed_out.then_some("signed_out"),
        });
        assert_eq!(read, case["expected"], "{name}");
    }
}

#[test]
fn every_kind_of_sign_in_is_told_apart() {
    let answer = |signed_in: bool, method: &str, provider: &str| {
        json!({
            "loggedIn": signed_in, "authMethod": method, "apiProvider": provider,
            "loginExpiresAt": null, "subscriptionType": "pro",
        })
    };
    use Billing::{Metered, Unknown};
    let not_applicable = Missing::NotApplicable;
    for (code, answer, auth, billing, reason) in [
        (
            1,
            answer(false, "none", "firstParty"),
            Auth::SignedOut,
            Unknown,
            Missing::SignedOut,
        ),
        (
            1,
            answer(false, "none", "gateway"),
            Auth::SignedOut,
            Unknown,
            Missing::SignedOut,
        ),
        (
            0,
            answer(true, "api_key", "firstParty"),
            Auth::ApiKey,
            Metered,
            not_applicable,
        ),
        (
            0,
            answer(true, "api_key_helper", "firstParty"),
            Auth::ApiKey,
            Metered,
            not_applicable,
        ),
        (
            0,
            answer(true, "third_party", "bedrock"),
            Auth::Bedrock,
            Metered,
            not_applicable,
        ),
        (
            0,
            answer(true, "third_party", "vertex"),
            Auth::Other,
            Metered,
            not_applicable,
        ),
        (
            0,
            answer(true, "claude.ai", "gateway"),
            Auth::Other,
            Unknown,
            not_applicable,
        ),
        (
            0,
            answer(true, "oauth_token", "firstParty"),
            Auth::Other,
            Unknown,
            not_applicable,
        ),
        (
            0,
            answer(true, "later", "firstParty"),
            Auth::Other,
            Unknown,
            not_applicable,
        ),
        (
            0,
            answer(true, "claude.ai", "later"),
            Auth::Other,
            Unknown,
            not_applicable,
        ),
    ] {
        let fake = Fake::ready(TESTED);
        fake.both();
        fake.answer(code, answer.clone());
        let (snapshot, problem) = fake.read();
        assert_eq!(snapshot.auth, Field::Known(auth), "{answer}");
        assert_eq!(snapshot.billing, Field::Known(billing), "{answer}");
        assert_eq!(snapshot.pools, Field::Missing(reason), "{answer}");
        assert_eq!(snapshot.plan, Field::Missing(reason), "{answer}");
        assert_eq!(problem, None);
        assert_eq!(fake.kept(), 0, "limits of the subscription are gone");
    }
}

#[test]
fn an_unknown_answer_is_not_guessed_and_keeps_the_limits() {
    let mut no_method = subscription("a");
    no_method.as_object_mut().unwrap().remove("authMethod");
    for (code, answer) in [
        (0, json!({})),
        (0, json!([])),
        (0, json!("Signed in")),
        (0, json!({ "loggedIn": "yes", "authMethod": "claude.ai" })),
        (0, no_method),
        // The exit code and the answer contradict each other.
        (1, subscription("a")),
        (2, subscription("a")),
        (
            0,
            json!({ "loggedIn": false, "authMethod": "none", "apiProvider": "firstParty" }),
        ),
    ] {
        let fake = Fake::ready(TESTED);
        fake.both();
        fake.answer(code, answer.clone());
        let failed = Answer::Failed(AdapterError::IncompatibleCli);
        assert_eq!(fake.claude.check().answer, failed, "{answer}");
        fake.answer(0, subscription("a"));
        assert_eq!(meters(&fake.read().0).len(), 2);
    }
}

#[test]
fn a_subscription_shows_its_limits_as_unresolved() {
    let fake = Fake::ready(TESTED);
    fake.both();
    let (snapshot, problem) = fake.read();
    assert_eq!(problem, None);
    assert_eq!(snapshot.auth, Field::Known(Auth::Subscription));
    assert_eq!(snapshot.billing, Field::Known(Billing::Unknown));
    assert_eq!(snapshot.plan, Field::Known("pro".into()));
    assert_eq!(snapshot.account, Field::Missing(Missing::NotReported));
    let Field::Known(pools) = &snapshot.pools else {
        panic!("limits expected")
    };
    assert_eq!(pools[0].identity, Identity::Unresolved);
    assert_eq!(snapshot.confirmed_pool(0), None);
    let [short, weekly] = meters(&snapshot) else {
        panic!("two meters expected")
    };
    assert_eq!(short.freshness, Freshness::Fresh);
    assert_eq!(short.rule, Field::Known(Rule::FirstUse));
    assert_eq!(weekly.rule, Field::Known(Rule::Unknown));
    assert!(
        [short, weekly]
            .iter()
            .all(|m| m.window() == Window::Unknown)
    );
    let text = to_string(&snapshot).unwrap();
    assert_eq!(from_str::<Snapshot>(&text).unwrap(), snapshot);
    // Nothing that names the person reaches the window or the disk.
    for private in ["private", "Private", "someone", "2027-01-25"] {
        assert!(!text.contains(private));
        for name in ["sign-in.json", "limits.json"] {
            assert!(
                !fs::read_to_string(fake.file(name))
                    .unwrap()
                    .contains(private)
            );
        }
    }
    let id = snapshot.installation.id;
    assert_eq!(fake.claude.inspect(id).unwrap().snapshot, snapshot);
    assert!(fake.claude.capabilities().refresh && !fake.claude.capabilities().execute);
}

#[test]
fn a_missing_or_old_limit_never_looks_like_a_new_period() {
    let fake = Fake::ready(TESTED);
    fake.sample(Value::Null, sample(41.2, NOW + 86 * HOUR));
    assert_eq!(meters(&fake.read().0).len(), 1);
    fake.sample(Value::Null, Value::Null);
    let (snapshot, _) = fake.read();
    assert!(meters(&snapshot).is_empty());

    fake.both();
    let freshness = |seconds| {
        fake.clock.set_wall(at(NOW + seconds));
        let (snapshot, _) = fake.read();
        let all = meters(&snapshot);
        assert!(all.iter().all(|m| m.window() == Window::Unknown));
        assert!(all.iter().all(|m| !m.has_inactive_evidence()));
        assert_eq!(known(&all[0].observed_at), "2026-12-26T10:00:00Z");
        [all[0].freshness.clone(), all[1].freshness.clone()]
    };
    let stale = Freshness::Stale;
    assert_eq!(freshness(HOUR), [Freshness::Fresh, Freshness::Fresh]);
    let old = stale(Missing::NotReported);
    assert_eq!(freshness(HOUR + 1), [old.clone(), old.clone()]);
    assert_eq!(freshness(2 * HOUR), [stale(Missing::Expired), old]);
    let expired = stale(Missing::Expired);
    assert_eq!(freshness(86 * HOUR), [expired.clone(), expired]);
}

#[test]
fn limits_show_without_a_plan() {
    for plan in [None, Some(Value::Null), Some(json!(""))] {
        let fake = Fake::ready(TESTED);
        fake.both();
        let mut answer = subscription("a");
        answer.as_object_mut().unwrap().remove("subscriptionType");
        if let Some(plan) = plan {
            answer["subscriptionType"] = plan;
        }
        fake.answer(0, answer);
        let (snapshot, problem) = fake.read();
        assert_eq!(problem, None);
        assert_eq!(snapshot.auth, Field::Known(Auth::Subscription));
        assert_eq!(snapshot.plan, Field::Missing(Missing::NotReported));
        assert_eq!(meters(&snapshot).len(), 2);
    }
}

#[test]
fn limits_of_one_sign_in_never_appear_for_another() {
    let fake = Fake::ready(TESTED);
    fake.both();
    let a = fs::read(fake.file("limits.json")).unwrap();
    assert_eq!(meters(&fake.read().0).len(), 2);

    // Same address and plan, but another sign-in.
    fake.clock.set_wall(at(NOW + 60));
    fake.answer(0, subscription("b"));
    let (snapshot, problem) = fake.read();
    assert_eq!(problem, Some(NoLimits::SignInChanged));
    assert_eq!(snapshot.pools, Field::Missing(Missing::NotReported));
    assert!(!fake.file("limits.json").exists());
    // A helper of the old session that finishes late changes nothing.
    fs::write(fake.file("limits.json"), a).unwrap();
    assert_eq!(fake.problem(), Some(NoLimits::Waiting));
    fake.sample(sample(7.0, NOW + 2 * HOUR), Value::Null);
    assert_eq!(meters(&fake.read().0).len(), 1);

    // Signing out and in again also starts over.
    fake.answer(1, json!({ "loggedIn": false, "authMethod": "none" }));
    assert_eq!(fake.problem(), None);
    assert_eq!(fake.kept(), 0);
    fake.answer(0, subscription("a"));
    assert_eq!(fake.problem(), Some(NoLimits::Waiting));

    // Without a sign-in that can be recognized there is nothing to compare.
    fake.both();
    for expires in [Value::Null, json!("soon"), json!(1)] {
        let mut answer = subscription("a");
        answer["loginExpiresAt"] = expires;
        fake.answer(0, answer);
        assert_eq!(fake.problem(), Some(NoLimits::SignInUnclear));
        assert_eq!(fake.kept(), 0);
    }
}

#[test]
fn without_the_helper_nothing_is_kept() {
    let fake = Fake::ready(TESTED);
    fake.both();
    let shown = fake.claude.status_line().look().shown;
    fake.claude
        .status_line()
        .change(Change::Remove, shown)
        .unwrap();
    assert_eq!(fake.kept(), 0);
    assert_eq!(fake.problem(), Some(NoLimits::Unavailable));
    assert_eq!(fake.kept(), 0);

    // The user took it out by hand. The next check cleans up.
    let fake = Fake::ready(TESTED);
    fake.both();
    fake.settings(&json!({}));
    assert_eq!(fake.problem(), Some(NoLimits::Unavailable));
    assert_eq!(fake.kept(), 0);
}

#[test]
fn damaged_files_are_not_shown() {
    let fake = Fake::ready(TESTED);
    for (used, resets_at) in [(140.0, NOW + HOUR), (5.0, NOW * 1000), (5.0, NOW - HOUR)] {
        fake.sample(sample(used, resets_at), Value::Null);
        assert!(meters(&fake.read().0).is_empty());
    }
    fs::write(fake.file("limits.json"), "{").unwrap();
    assert_eq!(fake.problem(), Some(NoLimits::Waiting));
    fs::write(fake.file("sign-in.json"), "{").unwrap();
    assert_eq!(fake.problem(), Some(NoLimits::Waiting));
    // A file where the folder should be.
    fs::remove_dir_all(fake.home.path.join("data")).unwrap();
    fs::write(fake.home.path.join("data"), "").unwrap();
    assert_eq!(fake.problem(), Some(NoLimits::StorageFailed));
}

#[test]
fn a_check_runs_only_the_version_and_the_status() {
    let fake = Fake::new(TESTED);
    fake.answer(0, subscription("a"));
    assert_eq!(fake.problem(), Some(NoLimits::Unavailable));
    // `--version`, `auth status --json`, and `-p /usage` (which fails without `.usage`).
    assert_eq!(starts(&fake.cli), 3);
    assert!(!fake.cli.with_extension("sent").exists());
    assert!(!fake.home.path.join(".claude").exists());
    assert_eq!(fake.kept(), 0);
}

#[test]
fn a_missing_cli_is_reported_as_missing() {
    let fake = Fake::new(TESTED);
    fs::remove_file(&fake.cli).unwrap();
    let checked = fake.claude.check();
    assert_eq!(checked.answer, Answer::NoCli(Unusable::Missing));
    let catalog = fake.home.catalog();
    assert!(catalog.scan(ProviderId::ClaudeCode).is_empty());
}

/// `src/Claude.test.tsx` shows these. To update the file after a change on
/// purpose, run this test with `MMS_UPDATE_FIXTURES=1`.
#[test]
fn the_window_gets_the_recorded_payloads() {
    let mut all = serde_json::Map::new();
    let mut record = |name: &str, checked: Checked<NoLimits>| {
        let mut checked = to_value(checked).unwrap();
        // These depend on the folder.
        let id = json!("00000000-0000-4000-8000-000000000001");
        for path in ["installation/id", "pools/known/0/allowance"] {
            if let Some(found) = checked.pointer_mut(&format!("/answer/read/snapshot/{path}")) {
                *found = id.clone();
            }
        }
        for (i, name) in ["2", "3"].iter().enumerate() {
            let path = format!("/answer/read/snapshot/pools/known/0/meters/known/{i}/id");
            if let Some(found) = checked.pointer_mut(&path) {
                *found = json!(format!("00000000-0000-4000-8000-00000000000{name}"));
            }
        }
        all.insert(name.into(), checked);
    };
    let fake = Fake::ready(TESTED);
    record("waiting", fake.claude.check());
    fake.sample(Value::Null, sample(41.2, NOW + 86 * HOUR));
    record("weekly_only", fake.claude.check());
    fake.both();
    record("short_and_weekly", fake.claude.check());
    let mut no_plan = subscription("a");
    no_plan.as_object_mut().unwrap().remove("subscriptionType");
    fake.answer(0, no_plan);
    record("plan_unknown", fake.claude.check());
    fake.answer(0, subscription("a"));
    fake.clock.set_wall(at(NOW + 3 * HOUR));
    record("expired", fake.claude.check());
    fake.answer(0, subscription("b"));
    record("sign_in_changed", fake.claude.check());
    let mut unclear = subscription("b");
    unclear["loginExpiresAt"] = Value::Null;
    fake.answer(0, unclear);
    record("sign_in_unclear", fake.claude.check());
    fake.answer(0, subscription("b"));
    fake.settings(&json!({}));
    record("unavailable", fake.claude.check());
    fake.answer(1, json!({ "loggedIn": false, "authMethod": "none" }));
    record("signed_out", fake.claude.check());
    fake.answer(0, json!({ "loggedIn": true, "authMethod": "api_key" }));
    record("api_key", fake.claude.check());
    fake.answer(0, json!({}));
    record("unreadable", fake.claude.check());

    let old = Fake::new("2.1.357");
    old.answer(0, subscription("a"));
    record("older_cli", old.claude.check());

    let fake = Fake::ready("9.9.9");
    fake.both();
    let untested = fake.claude.check();
    assert_eq!(untested.sign_in.evidence, Evidence::Untested);
    record("untested", untested);

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/claude-account-v1.json"
    );
    if std::env::var_os("MMS_UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&all).unwrap() + "\n";
        fs::write(path, text).unwrap();
    }
    let recorded: Value = from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(Value::Object(all), recorded);
}

mod start {
    use super::*;
    use mms_domain::{
        AccountId, AccountRef, AllowanceId, JobPermission, Permission, PoolId, WorkspaceId,
        adapter::{JobAnswer, Receipt, Request},
    };
    use uuid::Uuid;

    const OK: &str = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":1,"stop_reason":"end_turn","result":"discard this"}"#;

    fn pool() -> PoolId {
        PoolId {
            account: AccountRef {
                billing_account: AccountId(Uuid::from_u128(1)),
                workspace: WorkspaceId(Uuid::from_u128(2)),
            },
            allowance: AllowanceId(Uuid::from_u128(3)),
        }
    }

    impl Fake {
        fn cleared(mut self, billing: Billing) -> Self {
            self.claude = self.claude.with_fake_start(
                Permission::fake(ProviderId::ClaudeCode),
                pool(),
                billing,
            );
            self
        }

        fn request(&self) -> Request<'static> {
            Request {
                installation: self.claude.discover().unwrap()[0].id,
                pool: pool(),
                message: "Reply with OK.",
                until: at(NOW + 120),
                timeout_ms: 5000.try_into().unwrap(),
                max_output_bytes: 4096.try_into().unwrap(),
                cancelled: &|| false,
            }
        }

        fn sent(&self) -> Vec<Value> {
            fs::read_to_string(self.cli.with_extension("sent"))
                .unwrap_or_default()
                .lines()
                .map(|line| from_str(line).unwrap())
                .collect()
        }
    }

    #[test]
    fn scheduled_start_binds_direct_usage_to_the_isolated_account() {
        if common::ran_in_child() {
            return;
        }
        let mut f = Fake::new(TESTED);
        f.claude = f.claude.with_scheduled_starts();
        let mut auth = subscription("a");
        let org = Uuid::from_u128(45).to_string();
        auth["orgId"] = json!(org);
        auth["storedLoginOrganizationUuid"] = json!(org);
        f.answer(0, auth.clone());
        f.usage(0, usage_payload("a", "You are currently using your subscription to power your Claude Code usage\nCurrent session: 0% used\nCurrent week (all models): 22% used · resets Dec 29, 5am (UTC)"));
        let (reading, _) = f.read();
        let pool = reading.confirmed_pool(0).unwrap();
        assert_eq!(meters(&reading).len(), 2);
        fs::write(f.cli.with_extension("answer"), format!("0\n{OK}")).unwrap();
        let request = || Request {
            pool,
            ..f.request()
        };
        assert_eq!(
            f.claude.execute(request()),
            Ok(Receipt::Accepted { reset_at: None })
        );
        auth["email"] = json!("other@example.test");
        f.answer(0, auth);
        assert_eq!(
            f.claude.execute(request()),
            Err(AdapterError::AccountChanged)
        );
        assert_eq!(f.sent().len(), 1);
    }

    #[test]
    fn permission_and_evidence_are_independent() {
        if common::ran_in_child() {
            return;
        }
        let f = Fake::ready(TESTED);
        let req = f.request();
        let before = starts(&f.cli);
        assert_eq!(f.claude.execute(req), Err(AdapterError::Unsupported));
        assert_eq!(starts(&f.cli), before);
        let f = Fake::new(TESTED).cleared(Billing::Subscription);
        assert_eq!(
            f.claude.execute(f.request()),
            Err(AdapterError::UnavailableField)
        );
        assert!(f.sent().is_empty());
    }

    #[test]
    fn one_isolated_turn_without_confirmation_matches_the_manual_check() {
        if common::ran_in_child() {
            return;
        }
        let f = Fake::ready(TESTED).cleared(Billing::Subscription);
        let settings = f.home.path.join(".claude/settings.json");
        let mut user: Value = from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        user["hooks"] =
            json!({"SessionStart":[{"hooks":[{"type":"command","command":"touch hook"}]}]});
        f.settings(&user);
        let session = f.home.path.join(".claude/existing.jsonl");
        fs::write(&session, "existing").unwrap();
        let before = fs::read(&settings).unwrap();
        fs::write(f.cli.with_extension("answer"), format!("0\n{OK}")).unwrap();
        let req = f.request();
        let message = req.message;
        assert_eq!(
            f.claude.execute(req),
            Ok(Receipt::Accepted { reset_at: None })
        );
        let sent = f.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["files"], 0);
        assert_eq!(sent[0]["input"], message);
        assert_eq!(fs::read(&settings).unwrap(), before);
        assert_eq!(fs::read_to_string(session).unwrap(), "existing");
        assert!(!f.file("limits.json").exists());

        let doc = include_str!("../../../docs/providers/claude-live-start.md");
        let command = doc
            .split_once("| env ")
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0;
        let (controls, args) = command.split_once("claude -p").unwrap();
        let words = |s: &str| {
            s.split_whitespace()
                .filter(|w| *w != "\\")
                .map(|w| w.trim_matches('"').to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(sent[0]["args"], json!(words(&format!("-p{args}"))));
        let mut expected = json!({});
        for pair in words(controls) {
            let (k, v) = pair.split_once('=').unwrap();
            expected[k] = json!(v);
        }
        assert_eq!(sent[0]["controls"], expected);
    }

    #[test]
    fn a_queued_task_needs_its_own_permission_and_returns_the_answer() {
        if common::ran_in_child() {
            return;
        }
        let mut f = Fake::ready(TESTED).cleared(Billing::Subscription);
        fs::write(f.cli.with_extension("answer"), format!("0\n{OK}")).unwrap();
        assert!(f.claude.run_job(f.request()) == Err(AdapterError::Unsupported));
        assert!(f.sent().is_empty());
        let permission = JobPermission::fake(ProviderId::ClaudeCode);
        f.claude = f.claude.with_job_permission(permission);
        let text = JobAnswer::Text("discard this".into());
        assert!(f.claude.run_job(f.request()) == Ok(text));
        assert_eq!((f.sent().len(), &f.sent()[0]["files"]), (1, &json!(0)));
        let answer = OK.replace("end_turn", "tool_use");
        fs::write(f.cli.with_extension("answer"), format!("0\n{answer}")).unwrap();
        assert!(f.claude.run_job(f.request()) == Ok(JobAnswer::Uncertain));
    }

    #[test]
    fn uncertain_results_never_get_another_turn() {
        if common::ran_in_child() {
            return;
        }
        for (code, answer) in [
            ("0", OK.replace("false", "true")),
            ("1", OK.into()),
            ("1", r#"{"is_error":true,"api_error_status":429}"#.into()),
            ("1", "unknown option".into()),
            ("0", "{".into()),
            ("0", OK.replace("end_turn", "tool_use")),
            ("0", "x".repeat(8000)),
            ("hang", String::new()),
        ] {
            let f = Fake::ready(TESTED).cleared(Billing::Subscription);
            fs::write(f.cli.with_extension("answer"), format!("{code}\n{answer}")).unwrap();
            let mut req = f.request();
            let sent = f.cli.with_extension("sent");
            let interrupted = || fs::read(&sent).is_ok_and(|text| text.ends_with(b"\n"));
            if code == "hang" {
                req.cancelled = &interrupted;
            }
            assert_eq!(f.claude.execute(req), Ok(Receipt::Uncertain));
            assert_eq!(f.sent().len(), 1);
        }
    }

    #[test]
    fn the_last_status_must_be_the_scheduled_subscription() {
        if common::ran_in_child() {
            return;
        }
        use AdapterError::*;
        for (code, fields, reason) in [
            (
                1,
                json!({"loggedIn":false,"authMethod":"none"}),
                ExpiredLogin,
            ),
            (0, json!({"authMethod":"api_key"}), NotASubscription),
            (0, json!({"authMethod":"oauth_token"}), NotASubscription),
            (0, json!({"authMethod":"api_key_helper"}), NotASubscription),
            (0, json!({"apiProvider":"gateway"}), NotASubscription),
            (
                0,
                json!({"apiKeySource":"ANTHROPIC_API_KEY"}),
                NotASubscription,
            ),
            (0, json!({"loginExpiresAt":null}), AccountChanged),
            (0, subscription("b"), AccountChanged),
        ] {
            let f = Fake::ready(TESTED).cleared(Billing::Subscription);
            let mut answer = subscription("a");
            answer
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            f.answer(code, answer);
            assert_eq!(f.claude.execute(f.request()), Err(reason));
            assert!(f.sent().is_empty());
        }
    }

    #[test]
    fn unknown_routes_managed_settings_and_old_evidence_stop_before_print() {
        if common::ran_in_child() {
            return;
        }
        use AdapterError::*;
        for value in [
            json!({"env":{"ANTHROPIC_BASE_URL":"gateway"}}),
            json!({"apiKeyHelper":"test"}),
            json!({"unknown":true}),
        ] {
            let f = Fake::ready(TESTED).cleared(Billing::Subscription);
            f.settings(&value);
            assert_eq!(f.claude.execute(f.request()), Err(NotASubscription));
            assert!(f.sent().is_empty());
        }
        let f = Fake::ready(TESTED).cleared(Billing::Unknown);
        assert_eq!(f.claude.execute(f.request()), Err(NotASubscription));
        assert!(f.sent().is_empty());
        let f = Fake::ready("2.1.359").cleared(Billing::Subscription);
        assert_eq!(f.claude.execute(f.request()), Err(IncompatibleCli));
        assert!(f.sent().is_empty());
        let f = Fake::ready(TESTED).cleared(Billing::Subscription);
        let mut req = f.request();
        req.until = at(NOW);
        assert_eq!(f.claude.execute(req), Err(Timeout));
        f.clock.set_wall(at(NOW + 61));
        assert_eq!(f.claude.execute(f.request()), Err(UnavailableField));
        fs::create_dir(f.home.path.join("managed")).unwrap();
        assert_eq!(f.claude.execute(f.request()), Err(NotASubscription));
        assert!(f.sent().is_empty());
    }

    #[test]
    fn ordinary_settings_are_ignored_but_route_and_unknown_keys_still_refuse() {
        if common::ran_in_child() {
            return;
        }
        let f = Fake::ready(TESTED).cleared(Billing::Subscription);
        let mut settings = json!({
            "model":"haiku", "permissions":{"allow":["Read"], "defaultMode":"acceptEdits"},
            "theme":"light","language":"Japanese","editorMode":"vim",
            "spinnerTipsEnabled":false,"showTurnDuration":false,"verbose":true,
            "attribution":{"commit":"example"},"respectGitignore":false,
            "outputStyle":"Explanatory","promptSuggestionEnabled":false
        });
        f.settings(&settings);
        fs::write(f.cli.with_extension("answer"), format!("0\n{OK}")).unwrap();
        assert_eq!(
            f.claude.execute(f.request()),
            Ok(Receipt::Accepted { reset_at: None })
        );
        for key in [
            "env",
            "apiKeyHelper",
            "forceLoginMethod",
            "forceLoginOrgUUID",
            "awsAuthRefresh",
            "modelOverrides",
            "fastMode",
            "unknown",
        ] {
            settings[key] = json!("dummy");
            f.settings(&settings);
            assert_eq!(
                f.claude.execute(f.request()),
                Err(AdapterError::NotASubscription),
                "{key}"
            );
            settings.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(f.sent().len(), 1);
    }

    #[test]
    fn route_variables_refuse_before_any_cli_runs() {
        use std::env;
        if env::var_os("MMS_CLAUDE_ROUTE_TEST").is_some() {
            let f = Fake::ready(TESTED).cleared(Billing::Subscription);
            let req = f.request();
            let before = starts(&f.cli);
            assert_eq!(f.claude.execute(req), Err(AdapterError::NotASubscription));
            assert_eq!(starts(&f.cli), before);
            return;
        }
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ] {
            let child = common::clean_start_test()
                .env("MMS_CLAUDE_ROUTE_TEST", "1")
                .env(name, "dummy")
                .output()
                .unwrap();
            assert!(
                child.status.success()
                    && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
                "{name}"
            );
        }
    }
}
