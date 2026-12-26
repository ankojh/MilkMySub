//! Reading OpenCode through a fake CLI that prints the observed layout.
mod common;
use common::{Home, starts};
use mms_domain::{
    AllowanceId, Auth, Billing, Field, Freshness, Meter, Missing, Rule, Snapshot, UtcInstant,
    Window,
    adapter::{Adapter, AdapterError, Request},
    testing::FakeClock,
};
use mms_providers::{Answer, Checked, Evidence, Listed, OpenCode, Unusable, go_meters};
use serde_json::{Value, from_str, json, to_string, to_value};
use std::{fs, path::PathBuf, sync::Arc};

const TESTED: &str = "1.19.6";
const HOUR: i64 = 60 * 60;
/// Made-up names and kinds of a stored login. How a real one is listed after
/// the name was not observed.
const GO: (&str, &str) = ("OpenCode Go", "api");
const ZEN: (&str, &str) = ("OpenCode", "api");
const OPENAI: (&str, &str) = ("OpenAI", "oauth");

struct Fake {
    home: Home,
    cli: PathBuf,
    open_code: OpenCode,
}

fn at(hours: i64) -> UtcInstant {
    let at = time::OffsetDateTime::from_unix_timestamp(1_798_279_200 + hours * HOUR).unwrap();
    let text = at.format(&time::format_description::well_known::Rfc3339);
    UtcInstant::try_from(text.unwrap()).unwrap()
}

fn block(title: &str, items: &[(&str, &str)], count: &str) -> String {
    let mut text = format!("┌  {title}\n│\n");
    for (name, detail) in items {
        text += &format!("●  {name} \x1b[90m{detail}\n│\n");
    }
    text + &format!("└  {count}\n\n")
}

/// As 1.19.6 prints it, with the style codes.
fn list(stored: &[(&str, &str)], environment: &[(&str, &str)]) -> String {
    let title = "Credentials \x1b[90m/home/private/.local/share/opencode/auth.json";
    let mut text = block(title, stored, &format!("{} credentials", stored.len()));
    if !environment.is_empty() {
        let s = if environment.len() == 1 { "" } else { "s" };
        let count = format!("{} environment variable{s}", environment.len());
        text += &block("Environment", environment, &count);
    }
    text
}

impl Fake {
    fn new(version: &str) -> Self {
        let home = Home::new();
        let cli = home.install(".opencode/bin/opencode");
        fs::write(cli.with_extension("mode"), format!("{version}\n")).unwrap();
        let clock = Arc::new(FakeClock::new(at(0)));
        let open_code = OpenCode::new(Arc::new(home.catalog()), clock);
        Self {
            home,
            cli,
            open_code,
        }
    }

    fn answer(&self, code: i32, output: &str) {
        fs::write(self.cli.with_extension("auth"), format!("{code}\n{output}")).unwrap();
    }

    fn read(&self) -> (Snapshot, Option<Listed>) {
        match self.open_code.check().answer {
            Answer::Read {
                snapshot,
                limits_problem,
            } => (*snapshot, limits_problem),
            other => panic!("{other:?}"),
        }
    }
}

fn known<T: serde::Serialize>(field: &Field<T>) -> Value {
    match field {
        Field::Known(value) => to_value(value).unwrap(),
        Field::Missing(_) => Value::Null,
    }
}

fn reading(meter: &Meter) -> Value {
    json!({
        "used": known(&meter.reading)["usage"]["percentage"]["used"],
        "duration_seconds": known(&meter.duration_seconds),
        "reset_at": known(&meter.reset_at),
    })
}

fn allowance() -> AllowanceId {
    from_str("\"00000000-0000-4000-8000-000000000009\"").unwrap()
}

#[test]
fn recorded_answers_read_as_documented() {
    let text = include_str!("../../../fixtures/providers/opencode-go.json");
    let fixture: Value = from_str(text).unwrap();
    let fake = Fake::new(TESTED);
    for (name, case) in fixture["cases"].as_object().unwrap() {
        let expected = &case["expected"];
        let Some(lines) = case["auth_list"].as_array() else {
            let meters = go_meters(&case["usage"], allowance(), at(0));
            let meters: Vec<Value> = meters.iter().map(reading).collect();
            let mut expected = expected["meters"].clone();
            for meter in expected.as_array_mut().unwrap() {
                meter["used"] = json!(meter["used"].as_f64());
            }
            assert_eq!(json!(meters), expected, "{name}");
            continue;
        };
        let environment: Vec<(&str, &str)> = lines
            .iter()
            .filter_map(|line| line.as_str()?.rsplit_once(' '))
            .filter(|(_, variable)| variable.ends_with("_KEY"))
            .collect();
        fake.answer(0, &list(&[], &environment));
        let (snapshot, _) = fake.read();
        let signed_out = snapshot.pools == Field::Missing(Missing::SignedOut);
        let read = json!({
            "auth": known(&snapshot.auth), "billing": known(&snapshot.billing),
            "meters": [], "error": signed_out.then_some("signed_out"),
        });
        assert_eq!(&read, expected, "{name}");
    }
}

#[test]
fn go_stays_apart_from_zen_and_other_providers() {
    let listed = |go, zen, others: &[&str]| {
        let others = others.iter().map(|&name| name.into()).collect();
        Some(Listed { go, zen, others })
    };
    let fake = Fake::new(TESTED);
    use Missing::{NotApplicable, SignedOut, Unsupported};
    for (stored, environment, expected, missing) in [
        (&[][..], &[][..], None, SignedOut),
        (
            &[OPENAI],
            &[],
            listed(false, false, &["OpenAI"]),
            NotApplicable,
        ),
        // A Go Teams member has a personal key too, so the list is the same
        // for Go, Go Plus, Go Teams and a key without any subscription.
        (&[GO], &[], listed(true, false, &[]), Unsupported),
        (&[GO, ZEN], &[], listed(true, true, &[]), Unsupported),
        (&[ZEN], &[], listed(false, true, &[]), NotApplicable),
        (
            &[OPENAI, GO],
            &[("OpenAI", "OPENAI_API_KEY"), ("Örtlich 本", "KEY")],
            listed(true, false, &["OpenAI", "Örtlich 本"]),
            Unsupported,
        ),
    ] {
        fake.answer(0, &list(stored, environment));
        let (snapshot, listed) = fake.read();
        assert_eq!(listed, expected);
        let signed_in = expected.is_some();
        let auth = if signed_in {
            Auth::Other
        } else {
            Auth::SignedOut
        };
        assert_eq!(snapshot.auth, Field::Known(auth));
        assert_eq!(snapshot.billing, Field::Known(Billing::Unknown));
        assert_eq!(snapshot.plan, Field::Missing(missing));
        // Without an account no schedule can be tied to it, and nothing links
        // an OpenAI login here to the allowance that the Codex adapter reads.
        assert_eq!(snapshot.account, Field::Missing(missing));
        assert_eq!(snapshot.pools, Field::Missing(missing));
        assert_eq!(snapshot.confirmed_pool(0), None);
        let text = to_string(&fake.open_code.check()).unwrap();
        for private in ["private", "auth.json", "_KEY", "oauth"] {
            assert!(!text.contains(private), "{text}");
        }
    }
}

#[test]
fn plain_symbols_read_the_same() {
    let fake = Fake::new(TESTED);
    let styled = list(&[GO], &[("Anthropic", "ANTHROPIC_API_KEY")]);
    fake.answer(0, &styled);
    let (_, expected) = fake.read();
    let ascii = [
        ('┌', "T"),
        ('│', "|"),
        ('●', "•"),
        ('└', "—"),
        ('\n', "\r\n"),
    ];
    let plain = ascii
        .iter()
        .fold(styled.clone(), |text, (from, to)| text.replace(*from, to));
    let colored = styled.replace('●', "\x1b[34m●\x1b[39m");
    for output in [plain, colored] {
        fake.answer(0, &output);
        assert_eq!(fake.read().1, expected, "{output:?}");
    }
}

#[test]
fn an_unknown_layout_is_not_guessed() {
    let fake = Fake::new(TESTED);
    let good = list(&[GO], &[]);
    for (code, output) in [
        (0, String::new()),
        (0, "[]\n".into()),
        (0, "{\"credentials\":[]}\n".into()),
        (0, "OpenCode Go\n".into()),
        (1, good.clone()),
        (0, good.replace("1 credentials", "2 credentials")),
        (0, good.replace("1 credentials", "one credential")),
        (0, good.replace('●', "*")),
        (0, good.replace("OpenCode Go ", " ").replace("api", "")),
        (0, good.replace("OpenCode Go", &"x".repeat(201))),
        // Nothing marks where the name ends.
        (0, good.replace("\x1b[90m", "")),
        (
            0,
            good.replace("\x1b[90mapi", "api")
                .replace('●', "\x1b[34m●\x1b[39m"),
        ),
        // Cut off before the end.
        (0, good.split('└').next().unwrap().into()),
        (0, block("Environment", &[GO], "1 environment variable")),
    ] {
        fake.answer(code, &output);
        let failed = Answer::Failed(AdapterError::IncompatibleCli);
        assert_eq!(fake.open_code.check().answer, failed, "{output:?}");
    }
}

#[test]
fn a_moving_reset_is_no_reason_to_start() {
    let read = |now: UtcInstant, reset: UtcInstant, percent: Value, status: &str| {
        let window =
            json!({ "status": status, "percent": percent, "resetsAt": String::from(reset) });
        go_meters(&json!({ "usage": { "rolling": window } }), allowance(), now)
    };
    // Unused, so every answer puts the reset five hours after it was asked.
    let mut resets = vec![];
    for hour in 0..12 {
        let meters = read(at(hour), at(hour + 5), json!(0), "ok");
        let [meter] = &meters[..] else {
            panic!("one meter expected")
        };
        assert_eq!(meter.freshness, Freshness::Fresh);
        assert_eq!(meter.rule, Field::Known(Rule::FirstUse));
        assert_eq!(meter.window(), Window::Unknown);
        assert!(!meter.has_inactive_evidence());
        resets.push(known(&meter.reset_at));
    }
    resets.dedup();
    assert_eq!(resets.len(), 12);

    let meters = read(at(0), at(5), json!(100), "rate-limited");
    assert_eq!(meters[0].window(), Window::Exhausted);
    let meters = read(at(5), at(5), json!(30), "ok");
    assert_eq!(meters[0].freshness, Freshness::Stale(Missing::Expired));
    for percent in [json!(101), json!(-1), json!("30"), Value::Null] {
        assert!(read(at(0), at(5), percent, "ok").is_empty());
    }
}

#[test]
fn only_the_version_and_the_list_run() {
    let fake = Fake::new(TESTED);
    fake.answer(0, &list(&[GO], &[]));
    let (snapshot, _) = fake.read();
    // The fake CLI exits with an error for any other command.
    assert_eq!(starts(&fake.cli), 2);
    let id = snapshot.installation.id;
    assert_eq!(fake.open_code.inspect(id).unwrap().snapshot, snapshot);
    assert_eq!(starts(&fake.cli), 3);

    let can = fake.open_code.capabilities();
    assert!(can.discover && can.inspect && !can.refresh && !can.execute);
    let account = from_str(
        "{\"billing_account\":\"00000000-0000-4000-8000-000000000001\",\"workspace\":\"00000000-0000-4000-8000-000000000002\"}",
    )
    .unwrap();
    let unsupported = Some(AdapterError::Unsupported);
    assert_eq!(fake.open_code.refresh(id, account).err(), unsupported);
    let request = Request {
        installation: id,
        pool: mms_domain::PoolId {
            account,
            allowance: allowance(),
        },
        message: "hi",
        until: UtcInstant::try_from("2026-01-01T00:01:00Z".to_owned()).unwrap(),
        timeout_ms: 1000.try_into().unwrap(),
        max_output_bytes: 1000.try_into().unwrap(),
        cancelled: &|| false,
    };
    assert_eq!(fake.open_code.execute(request).err(), unsupported);
    assert_eq!(starts(&fake.cli), 3);
}

/// `src/OpenCode.test.tsx` shows these. To update the file after a change on
/// purpose, run this test with `MMS_UPDATE_FIXTURES=1`.
#[test]
fn the_window_gets_the_recorded_payloads() {
    let mut all = serde_json::Map::new();
    let mut record = |name: &str, checked: Checked<Listed>| {
        let mut checked = to_value(checked).unwrap();
        // This depends on the folder.
        if let Some(id) = checked.pointer_mut("/answer/read/snapshot/installation/id") {
            *id = json!("00000000-0000-4000-8000-000000000001");
        }
        all.insert(name.into(), checked);
    };
    let fake = Fake::new(TESTED);
    for (name, stored) in [
        ("signed_out", &[][..]),
        ("third_party", &[("Anthropic", "api")]),
        ("open_ai", &[OPENAI]),
        ("zen", &[ZEN]),
        ("go", &[GO, ZEN]),
        ("go_and_open_ai", &[GO, OPENAI]),
    ] {
        fake.answer(0, &list(stored, &[]));
        record(name, fake.open_code.check());
    }
    fake.answer(1, "");
    record("unreadable", fake.open_code.check());
    fs::remove_file(&fake.cli).unwrap();
    let missing = fake.open_code.check();
    assert_eq!(missing.answer, Answer::NoCli(Unusable::Missing));
    assert!(
        fake.home
            .catalog()
            .discover(mms_domain::ProviderId::OpenCode, &|| false)
            .is_empty()
    );
    record("missing", missing);

    let fake = Fake::new("9.9.9");
    fake.answer(0, &list(&[GO], &[]));
    let untested = fake.open_code.check();
    assert_eq!(untested.sign_in.evidence, Evidence::Untested);
    record("untested", untested);

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/opencode-account-v1.json"
    );
    if std::env::var_os("MMS_UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&all).unwrap() + "\n";
        fs::write(path, text).unwrap();
    }
    let recorded: Value = from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(Value::Object(all), recorded);
}
