//! Reading Codex through a fake app server that replays scripts.
mod common;
use common::{Home, starts};
use mms_domain::{
    Auth, Field, Freshness, Identity, Meter, Missing, Period, ProviderId, Rule, Scope, Snapshot,
    UtcInstant,
    adapter::{Adapter, AdapterError},
    testing::FakeClock,
};
use mms_providers::{Answer, Catalog, Codex, Evidence, Unusable};
use serde_json::{Value, from_str, json, to_string, to_value};
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const TESTED: &str = "0.180.0";

struct Fake {
    _home: Home,
    cli: PathBuf,
    catalog: Arc<Catalog>,
    codex: Codex,
}

impl Fake {
    fn new(version: &str, script: Value) -> Self {
        let home = Home::new();
        let cli = home.install(".local/bin/codex");
        fs::write(cli.with_extension("mode"), format!("codex-cli {version}\n")).unwrap();
        let catalog = Arc::new(home.catalog());
        let now = UtcInstant::try_from("2026-12-26T10:00:00Z".to_owned()).unwrap();
        let codex = Codex::new(catalog.clone(), Arc::new(FakeClock::new(now)));
        let fake = Self {
            _home: home,
            cli,
            catalog,
            codex,
        };
        fake.script(script);
        fake
    }

    /// Replace the script, and count starts and messages from zero.
    fn script(&self, script: Value) {
        fs::write(self.cli.with_extension("server"), script.to_string()).unwrap();
        for file in ["served", "asked"] {
            let _ = fs::remove_file(self.cli.with_extension(file));
        }
    }

    fn inspect(&self) -> Result<Snapshot, AdapterError> {
        let installation = self.codex.discover().unwrap()[0].id;
        Ok(self.codex.inspect(installation)?.snapshot)
    }

    fn servers(&self) -> usize {
        fs::read(self.cli.with_extension("served")).map_or(0, |all| all.len())
    }

    fn received(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.cli.with_extension("asked")).unwrap();
        text.lines().map(|line| from_str(line).unwrap()).collect()
    }

    fn methods(&self) -> Vec<String> {
        let all = self.received().into_iter();
        all.filter_map(|m| Some(m["method"].as_str()?.to_owned()))
            .collect()
    }
}

fn ok(result: Value) -> Value {
    json!({ "id": "$id", "result": result })
}

fn error(code: i64) -> Value {
    json!({ "id": "$id", "error": { "code": code, "message": "private-detail" } })
}

fn plus(account: &str) -> Value {
    json!({
        "account": {
            "type": "chatgpt", "email": "someone@example.com",
            "planType": "plus", "workspaceName": null,
        },
        "requiresOpenaiAuth": true,
        "userId": "user-private",
        "workspaceRouting": { "chatgptAccountId": account },
    })
}

fn window(used: Value, minutes: Value, resets_at: Value) -> Value {
    json!({ "usedPercent": used, "windowDurationMins": minutes, "resetsAt": resets_at })
}

fn group(id: &str, used: i64) -> Value {
    json!({
        "limitId": id,
        "limitName": null,
        "primary": window(json!(used), json!(300), json!(1_798_286_400)),
        "secondary": window(json!(80), json!(10_080), json!(1_798_588_800)),
        "credits": { "hasCredits": false, "unlimited": false, "balance": null },
    })
}

fn limits(account: &str, used: i64) -> Value {
    json!({ "accountId": account, "rateLimits": group("codex", used) })
}

/// One server that answers every read the same way.
fn server(account: Value, limits: Value) -> Value {
    json!({ "account/read": [[account]], "account/rateLimits/read": [[limits]] })
}

fn normal() -> Value {
    server(ok(plus("acct-private")), ok(limits("acct-private", 25)))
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

fn used(meter: &Meter) -> Value {
    known(&meter.reading)["usage"]["percentage"]["used"].clone()
}

#[test]
fn recorded_responses_read_as_documented() {
    let text = include_str!("../../../fixtures/providers/codex.json");
    let fixture: Value = from_str(text).unwrap();
    for (name, case) in fixture["cases"].as_object().unwrap() {
        let limits = match case.get("limits") {
            Some(limits) => ok(limits.clone()),
            None => error(-32600),
        };
        let fake = Fake::new(TESTED, json!([server(ok(case["account"].clone()), limits)]));
        let snapshot = fake.inspect().unwrap();
        let all: Vec<Value> = meters(&snapshot)
            .iter()
            .map(|meter| {
                json!({
                    "used": used(meter).as_f64().unwrap() as i64,
                    "duration_seconds": known(&meter.duration_seconds),
                    "reset_at": known(&meter.reset_at),
                })
            })
            .collect();
        let signed_out = snapshot.pools == Field::Missing(Missing::SignedOut);
        let read = json!({
            "auth": known(&snapshot.auth),
            "billing": known(&snapshot.billing),
            "meters": all,
            "error": signed_out.then_some("signed_out"),
        });
        assert_eq!(read, case["expected"], "{name}");
    }
}

#[test]
fn usage_and_both_resets_are_mapped_once() {
    let fake = Fake::new(TESTED, json!([normal()]));
    let snapshot = fake.inspect().unwrap();
    let [short, weekly] = meters(&snapshot) else {
        panic!("two meters expected")
    };
    assert_eq!((used(short), used(weekly)), (json!(25.0), json!(80.0)));
    assert_eq!(known(&short.duration_seconds), 300 * 60);
    assert_eq!(known(&weekly.duration_seconds), 7 * 24 * 60 * 60);
    assert_eq!(known(&short.reset_at), "2026-12-26T12:00:00Z");
    assert_eq!(known(&weekly.reset_at), "2026-12-30T00:00:00Z");
    assert_eq!(short.period, Field::Known(Period::Short));
    assert_eq!(weekly.period, Field::Known(Period::Weekly));
    assert_eq!(short.rule, Field::Known(Rule::FirstUse));
    assert_eq!(weekly.rule, Field::Known(Rule::Unknown));
    // The UI contract accepts it, so it must survive a round trip.
    let text = to_string(&snapshot).unwrap();
    assert_eq!(from_str::<Snapshot>(&text).unwrap(), snapshot);
}

#[test]
fn a_refresh_starts_no_thread_turn_or_login() {
    let fake = Fake::new(TESTED, json!([normal()]));
    let snapshot = fake.inspect().unwrap();
    let Field::Known(account) = snapshot.account else {
        panic!("the account has an ID")
    };
    fake.script(json!([normal()]));
    let again = fake.codex.refresh(snapshot.installation.id, account);
    assert_eq!(
        again.unwrap().snapshot,
        snapshot,
        "the same account keeps its IDs"
    );
    assert_eq!(
        fake.methods(),
        [
            "initialize",
            "initialized",
            "account/read",
            "account/rateLimits/read"
        ]
    );
    let received = fake.received();
    assert_eq!(received[2]["params"], json!({ "refreshToken": false }));
    assert_eq!(
        received[0]["params"]["capabilities"],
        json!({ "explicitGatewayOauth": true })
    );
    assert!(!fake.codex.capabilities().execute);
}

#[test]
fn notifications_unknown_fields_and_server_requests_do_not_confuse_answers() {
    let mut account = plus("acct-private");
    account["fromTheFuture"] = json!({ "deep": [1, 2] });
    let mut future = limits("acct-private", 25);
    future["rateLimits"]["primary"]["unheardOf"] = json!("value");
    let script = json!([{
        "account/read": [[
            { "method": "remoteControl/status/changed", "params": { "status": "x" } },
            { "id": "server-1", "method": "account/chatgptAuthTokens/refresh", "params": {} },
            { "id": 1, "result": { "late": true } },
            ok(account),
        ]],
        "account/rateLimits/read": [[
            { "method": "never/seen/before" },
            { "id": 77, "result": {} },
            ok(future),
        ]],
    }]);
    let fake = Fake::new(TESTED, script);
    let snapshot = fake.inspect().unwrap();
    assert_eq!(meters(&snapshot).len(), 2);
    assert_eq!(fake.servers(), 1);
    // The request for tokens is refused, not answered.
    let received = fake.received();
    let reply = received.iter().find(|m| m["id"] == "server-1").unwrap();
    assert_eq!(reply["error"]["code"], -32601);
    assert!(reply.get("result").is_none());
}

#[test]
fn a_server_that_exits_or_stops_halfway_is_started_again() {
    for broken in ["", "{\"id\":2,\"resu"] {
        let bad = json!({ "account/read": [[broken]] });
        let fake = Fake::new(TESTED, json!([bad, normal()]));
        assert_eq!(meters(&fake.inspect().unwrap()).len(), 2);
        assert_eq!(fake.servers(), 2);

        fake.script(json!([bad]));
        assert_eq!(fake.inspect(), Err(AdapterError::IncompatibleCli));
        assert_eq!(fake.servers(), 3, "attempts are bounded");
    }
}

#[test]
fn an_overloaded_server_gets_a_few_spaced_attempts() {
    let busy = server(ok(plus("acct-private")), error(-32001));
    let fake = Fake::new(TESTED, json!([busy, normal()]));
    assert_eq!(meters(&fake.inspect().unwrap()).len(), 2);

    fake.script(json!([busy]));
    let began = Instant::now();
    let snapshot = fake.inspect().unwrap();
    assert!(began.elapsed() >= Duration::from_millis(1250));
    assert_eq!(fake.servers(), 3);
    assert_eq!(snapshot.plan, Field::Known("plus".into()));
    let Answer::Read { limits_problem, .. } = fake.codex.check().answer else {
        panic!("the account can be read")
    };
    let throttled = AdapterError::Throttled { retry_after: None };
    assert_eq!(limits_problem, Some(throttled));
}

#[test]
fn an_error_for_the_limits_keeps_the_plan_and_hides_the_message() {
    let fake = Fake::new(
        TESTED,
        json!([server(ok(plus("acct-private")), error(-32603))]),
    );
    let checked = fake.codex.check();
    assert_eq!(fake.servers(), 1, "not worth another attempt");
    assert!(!to_string(&checked).unwrap().contains("private"));
    let Answer::Read {
        snapshot,
        limits_problem,
    } = checked.answer
    else {
        panic!("the account can be read")
    };
    assert_eq!(limits_problem, Some(AdapterError::UnavailableField));
    assert_eq!(snapshot.plan, Field::Known("plus".into()));
    assert_eq!(snapshot.pools, Field::Missing(Missing::NotReported));
}

#[test]
fn a_weekly_plan_has_no_five_hour_meter() {
    let mut weekly = limits("acct-private", 0);
    weekly["rateLimits"]["primary"] = window(json!(10), json!(10_080), json!(1_798_588_800_i64));
    weekly["rateLimits"]["secondary"] = Value::Null;
    let mut account = plus("acct-private");
    account["account"]["planType"] = json!("pro");
    let fake = Fake::new(TESTED, json!([server(ok(account), ok(weekly))]));
    let snapshot = fake.inspect().unwrap();
    assert_eq!(snapshot.plan, Field::Known("pro".into()));
    let [meter] = meters(&snapshot) else {
        panic!("one meter expected")
    };
    // Its place as the primary meter must not make it a five-hour one.
    assert_eq!(meter.period, Field::Known(Period::Weekly));
    assert_eq!(meter.rule, Field::Known(Rule::Unknown));
}

#[test]
fn without_a_chatgpt_sign_in_the_limits_are_not_asked_for() {
    for (account, auth, reason) in [
        (Value::Null, Auth::SignedOut, Missing::SignedOut),
        (
            json!({ "type": "apiKey" }),
            Auth::ApiKey,
            Missing::NotApplicable,
        ),
        (
            json!({ "type": "amazonBedrock" }),
            Auth::Bedrock,
            Missing::NotApplicable,
        ),
        (
            json!({ "type": "gcp" }),
            Auth::Other,
            Missing::NotApplicable,
        ),
        (
            json!({ "type": "later" }),
            Auth::Other,
            Missing::NotApplicable,
        ),
    ] {
        let answer = json!({ "account": account, "requiresOpenaiAuth": true });
        let fake = Fake::new(TESTED, json!([server(ok(answer), error(-32600))]));
        let snapshot = fake.inspect().unwrap();
        assert_eq!(snapshot.auth, Field::Known(auth));
        assert_eq!(snapshot.pools, Field::Missing(reason));
        assert_eq!(snapshot.plan, Field::Missing(reason));
        let methods = fake.methods();
        assert_eq!(methods, ["initialize", "initialized", "account/read"]);
    }
}

#[test]
fn a_repeated_group_is_shown_once() {
    let mut answer = limits("acct-private", 25);
    let mut spark = group("codex_model_x", 5);
    spark["limitName"] = json!("Model X");
    answer["rateLimitsByLimitId"] = json!({ "a_first": group("a_first", 1), "codex": group("codex", 25), "codex_model_x": spark });
    let fake = Fake::new(
        TESTED,
        json!([server(ok(plus("acct-private")), ok(answer))]),
    );
    let snapshot = fake.inspect().unwrap();
    let all = meters(&snapshot);
    let scopes: Vec<_> = all.iter().step_by(2).map(|m| m.scope.clone()).collect();
    assert_eq!(
        scopes,
        [
            Field::Known(Scope::Account),
            Field::Known(Scope::ModelGroup("a_first".into())),
            Field::Known(Scope::ModelGroup("Model X".into())),
        ]
    );
    assert_eq!(all.len(), 6);
    let mut ids: Vec<_> = all.iter().map(|m| m.id.0).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 6);
    assert_eq!(all[2].rule, Field::Known(Rule::Unknown));
}

#[test]
fn answers_from_before_an_account_change_are_dropped() {
    let changed = json!({ "method": "account/updated", "params": { "authMode": "chatgpt" } });
    let script = json!([{
        "account/read": [[ok(plus("acct-old"))], [ok(plus("acct-new"))]],
        "account/rateLimits/read": [
            [changed, ok(limits("acct-old", 99))],
            [ok(limits("acct-new", 7))],
        ],
    }]);
    let fake = Fake::new(TESTED, script);
    let new = fake.inspect().unwrap();
    assert_eq!(used(&meters(&new)[0]), 7.0);

    fake.script(json!([server(
        ok(plus("acct-old")),
        ok(limits("acct-old", 99))
    )]));
    let old = fake.inspect().unwrap();
    assert_ne!(old.account, new.account);
    let Field::Known(account) = new.account else {
        panic!("the account has an ID")
    };
    let refreshed = fake.codex.refresh(new.installation.id, account);
    assert_eq!(refreshed, Err(AdapterError::AccountChanged));

    fake.script(json!([{
        "account/read": [[ok(plus("acct-old"))]],
        "account/rateLimits/read": [[changed, ok(limits("acct-old", 99))]],
    }]));
    assert_eq!(fake.inspect(), Err(AdapterError::AccountChanged));
}

/// When the limits fail, only the label and the plan may show who signed in.
#[test]
fn a_refresh_without_limits_still_shows_who_is_signed_in() {
    let fake = Fake::new(TESTED, json!([normal()]));
    let old = fake.inspect().unwrap();
    let Field::Known(account) = old.account else {
        panic!("the account has an ID")
    };
    let mut other = plus("unused");
    other["workspaceRouting"] = Value::Null;
    other["account"]["email"] = json!("else@example.com");
    other["account"]["planType"] = json!("pro");
    let refresh = |account_answer: Value| {
        fake.script(json!([server(ok(account_answer), error(-32603))]));
        fake.codex.refresh(old.installation.id, account)
    };
    let read = refresh(other).unwrap();
    assert_eq!(read.problem, Some(AdapterError::UnavailableField));
    assert_eq!(read.snapshot.account, Field::Missing(Missing::NotReported));
    assert_eq!(read.snapshot.label, Field::Known("e•••@example.com".into()));
    assert_eq!(read.snapshot.plan, Field::Known("pro".into()));
    assert_eq!(read.snapshot.pools, Field::Missing(Missing::NotReported));
    // An ID settles it.
    let named = refresh(plus("acct-other"));
    assert_eq!(named, Err(AdapterError::AccountChanged));
}

#[test]
fn an_update_during_the_read_leads_to_a_second_read() {
    let update = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": { "limitId": "codex", "primary": { "usedPercent": 26 } } },
    });
    let script = json!([{
        "account/read": [[ok(plus("acct-private"))]],
        "account/rateLimits/read": [
            [update, ok(limits("acct-private", 25))],
            [ok(limits("acct-private", 26))],
        ],
    }]);
    let fake = Fake::new(TESTED, script);
    let snapshot = fake.inspect().unwrap();
    assert_eq!(used(&meters(&snapshot)[0]), 26.0);
    // Nothing from the sparse update replaced a value.
    assert!(!known(&meters(&snapshot)[0].reset_at).is_null());
}

#[test]
fn an_account_is_recognized_only_by_consistent_ids() {
    let mut nameless = plus("acct-private");
    nameless["userId"] = Value::Null;
    for (account, limits) in [
        (nameless, limits("acct-private", 25)),
        (plus("acct-one"), limits("acct-two", 25)),
    ] {
        let fake = Fake::new(TESTED, json!([server(ok(account), ok(limits))]));
        let snapshot = fake.inspect().unwrap();
        assert_eq!(snapshot.account, Field::Missing(Missing::NotReported));
        let Field::Known(pools) = &snapshot.pools else {
            panic!("the limits stay visible")
        };
        assert_eq!(pools[0].identity, Identity::Unresolved);
        assert_eq!(meters(&snapshot).len(), 2);
    }
    let fake = Fake::new(TESTED, json!([normal()]));
    let snapshot = fake.inspect().unwrap();
    assert_eq!(snapshot.label, Field::Known("s•••@example.com".into()));
    let text = to_string(&snapshot).unwrap();
    assert!(!text.contains("private") && !text.contains("someone"));
}

#[test]
fn an_untested_version_is_read_with_a_note() {
    let fake = Fake::new("0.999.0", json!([normal()]));
    let checked = fake.codex.check();
    assert_eq!(checked.version.as_deref(), Some("0.999.0"));
    assert_eq!(checked.sign_in.evidence, Evidence::Untested);
    assert_eq!(checked.limits.evidence, Evidence::Untested);
    let Answer::Read { snapshot, .. } = checked.answer else {
        panic!("valid answers are shown")
    };
    assert_eq!(meters(&snapshot).len(), 2);
    // How a period starts was checked for the tested version only.
    assert_eq!(meters(&snapshot)[0].rule, Field::Known(Rule::Unknown));

    // Other shapes are unavailable, with a reason, and never guessed.
    fake.script(json!([server(
        ok(plus("acct-private")),
        ok(json!({ "limits": [] }))
    )]));
    let Answer::Read {
        snapshot,
        limits_problem,
    } = fake.codex.check().answer
    else {
        panic!("the account is still valid")
    };
    assert_eq!(limits_problem, Some(AdapterError::IncompatibleCli));
    assert_eq!(snapshot.pools, Field::Missing(Missing::Unsupported));

    fake.script(json!([server(ok(json!({ "user": 1 })), error(-32601))]));
    let failed = Answer::Failed(AdapterError::IncompatibleCli);
    assert_eq!(fake.codex.check().answer, failed);
}

#[test]
fn an_impossible_value_is_dropped_and_the_others_stay() {
    let mut answer = limits("acct-private", 140);
    let milliseconds = json!(1_798_588_800_000_i64);
    answer["rateLimits"]["secondary"] = window(json!(80), json!(-5), milliseconds);
    let fake = Fake::new(
        TESTED,
        json!([server(ok(plus("acct-private")), ok(answer))]),
    );
    let snapshot = fake.inspect().unwrap();
    let [first, second] = meters(&snapshot) else {
        panic!("two meters expected")
    };
    let unverified = Missing::Unverified;
    assert_eq!(first.reading, Field::Missing(unverified));
    assert_eq!(first.freshness, Freshness::Unavailable(unverified));
    assert_eq!(known(&first.reset_at), "2026-12-26T12:00:00Z");
    assert_eq!(used(second), 80.0);
    assert_eq!(second.duration_seconds, Field::Missing(unverified));
    assert_eq!(second.reset_at, Field::Missing(unverified));
}

#[test]
fn a_silent_server_times_out_and_exit_ends_it() {
    let silent = json!([{ "account/read": [[]] }]);
    let fake = Fake::new(TESTED, silent.clone());
    let clock = Arc::new(FakeClock::new(
        UtcInstant::try_from("2026-12-26T10:00:00Z".to_owned()).unwrap(),
    ));
    let hasty = Codex::new(fake.catalog.clone(), clock).with_timeout(Duration::from_secs(1));
    let installation = hasty.discover().unwrap()[0].id;
    assert_eq!(hasty.inspect(installation), Err(AdapterError::Timeout));

    fake.script(silent);
    thread::scope(|scope| {
        let reading = scope.spawn(|| fake.codex.check().answer);
        let began = Instant::now();
        while fake.servers() == 0 {
            assert!(began.elapsed() < Duration::from_secs(8));
            thread::sleep(Duration::from_millis(10));
        }
        let closing = Instant::now();
        fake.catalog.shut_down();
        assert!(closing.elapsed() < Duration::from_secs(3));
        let cancelled = Answer::Failed(AdapterError::Cancelled);
        assert_eq!(reading.join().unwrap(), cancelled);
    });
    let before = starts(&fake.cli);
    assert_eq!(
        fake.codex.inspect(installation),
        Err(AdapterError::Cancelled)
    );
    assert_eq!(starts(&fake.cli), before, "nothing runs after exit");
    // Windows refuses to delete a running program.
    fs::remove_file(&fake.cli).unwrap();
}

#[test]
fn a_missing_cli_is_reported_as_missing() {
    let catalog = Arc::new(Home::new().catalog());
    assert!(catalog.scan(ProviderId::Codex).is_empty());
    let now = UtcInstant::try_from("2026-12-26T10:00:00Z".to_owned()).unwrap();
    let checked = Codex::new(catalog, Arc::new(FakeClock::new(now))).check();
    assert_eq!(checked.answer, Answer::NoCli(Unusable::Missing));
    assert_eq!(checked.version, None);
}

/// `src/Codex.test.tsx` shows these. To update the file after a change on
/// purpose, run this test with `MMS_UPDATE_FIXTURES=1`.
#[test]
fn the_window_gets_the_recorded_payloads() {
    let mut pro = plus("acct-private");
    pro["account"]["planType"] = json!("pro");
    let mut weekly = limits("acct-private", 0);
    weekly["rateLimits"]["primary"] = weekly["rateLimits"]["secondary"].take();
    let without = |account: Value| {
        let answer = json!({ "account": account, "requiresOpenaiAuth": true });
        server(ok(answer), error(-32600))
    };
    let mut all = serde_json::Map::new();
    for (name, version, script) in [
        ("short_and_weekly", TESTED, normal()),
        ("weekly_only", TESTED, server(ok(pro), ok(weekly))),
        ("signed_out", TESTED, without(Value::Null)),
        ("api_key", TESTED, without(json!({ "type": "apiKey" }))),
        ("untested", "0.999.0", normal()),
        (
            "untested_unreadable_limits",
            "0.999.0",
            server(ok(plus("acct-private")), ok(json!({}))),
        ),
        (
            "busy",
            TESTED,
            server(ok(plus("acct-private")), error(-32001)),
        ),
        ("unreadable", TESTED, server(ok(json!({})), ok(json!({})))),
    ] {
        let fake = Fake::new(version, json!([script]));
        let mut checked = to_value(fake.codex.check()).unwrap();
        if let Some(id) = checked.pointer_mut("/answer/read/snapshot/installation/id") {
            // It depends on the folder, and so do IDs of unidentified limits.
            *id = json!("00000000-0000-4000-8000-000000000001");
        }
        all.insert(name.into(), checked);
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/codex-account-v1.json"
    );
    if std::env::var_os("MMS_UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&all).unwrap() + "\n";
        fs::write(path, text).unwrap();
    }
    let recorded: Value = from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(Value::Object(all), recorded);
}
