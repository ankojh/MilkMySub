//! Reads the audited response shapes into the shared contracts. The
//! adapters give the same results (`codex.rs`, `claude.rs`, `opencode.rs`).
use mms_domain::{Auth, Billing, Percentage, ProviderId, StartEvidence, UtcInstant};
use mms_providers::{Evidence, compatibility, start_evidence};
use serde_json::{Value, from_str, json, to_value};
use time::OffsetDateTime;

const PROVIDERS: [(ProviderId, &str); 3] = [
    (
        ProviderId::Codex,
        include_str!("../../../fixtures/providers/codex.json"),
    ),
    (
        ProviderId::ClaudeCode,
        include_str!("../../../fixtures/providers/claude-code.json"),
    ),
    (
        ProviderId::OpenCode,
        include_str!("../../../fixtures/providers/opencode-go.json"),
    ),
];

fn unix(seconds: &Value) -> Value {
    let Some(seconds) = seconds.as_i64() else {
        return Value::Null;
    };
    let at = OffsetDateTime::from_unix_timestamp(seconds).unwrap();
    iso(&json!(
        at.format(&time::format_description::well_known::Rfc3339)
            .unwrap()
    ))
}

fn iso(text: &Value) -> Value {
    to_value(UtcInstant::try_from(text.as_str().unwrap().to_owned()).unwrap()).unwrap()
}

fn meter(used: &Value, seconds: Option<u64>, reset_at: Value) -> Value {
    Percentage::try_from(used.as_f64().unwrap()).unwrap();
    json!({ "used": used, "duration_seconds": seconds, "reset_at": reset_at })
}

/// Sign-in, billing, meters and error, in that order.
type Read = (Option<Auth>, Billing, Vec<Value>, Option<&'static str>);

fn codex(case: &Value) -> Read {
    let auth = match case["account"]["account"]["type"].as_str() {
        None => {
            return (
                Some(Auth::SignedOut),
                Billing::Unknown,
                vec![],
                signed_out(),
            );
        }
        Some("chatgpt") => Auth::ChatGpt,
        Some("apiKey") => return (Some(Auth::ApiKey), Billing::Metered, vec![], None),
        Some(_) => Auth::Other,
    };
    let limits = &case["limits"]["rateLimits"];
    let credits = &limits["credits"];
    let billing = match (&credits["hasCredits"], &credits["unlimited"]) {
        (Value::Bool(false), Value::Bool(false)) => Billing::Subscription,
        (Value::Bool(_), Value::Bool(_)) => Billing::Mixed,
        _ => Billing::Unknown,
    };
    let meters = ["primary", "secondary"]
        .map(|name| &limits[name])
        .into_iter()
        .filter(|window| !window.is_null())
        .map(|window| {
            let seconds = window["windowDurationMins"].as_u64().map(|mins| mins * 60);
            meter(&window["usedPercent"], seconds, unix(&window["resetsAt"]))
        });
    (Some(auth), billing, meters.collect(), None)
}

fn claude_code(case: &Value) -> Read {
    if let Some(input) = case.get("status_line") {
        let meters = [("five_hour", 5 * 3600), ("seven_day", 7 * 86400)]
            .into_iter()
            .filter_map(|(name, seconds)| Some((input.get("rate_limits")?.get(name)?, seconds)))
            .map(|(window, seconds)| {
                let reset_at = unix(&window["resets_at"]);
                meter(&window["used_percentage"], Some(seconds), reset_at)
            });
        return (None, Billing::Unknown, meters.collect(), None);
    }
    let account = &case["account"];
    let (auth, billing) = match (&account["authMethod"], &account["apiProvider"]) {
        _ if account["loggedIn"] == false => {
            assert_eq!(case["exit_code"], 1);
            return (
                Some(Auth::SignedOut),
                Billing::Unknown,
                vec![],
                signed_out(),
            );
        }
        (_, provider) if provider == "bedrock" => (Auth::Bedrock, Billing::Metered),
        (method, _) if method == "api_key" => (Auth::ApiKey, Billing::Metered),
        // A token names no plan, so what pays for it is unknown.
        _ => (Auth::Other, Billing::Unknown),
    };
    (Some(auth), billing, vec![], None)
}

fn opencode_go(case: &Value) -> Read {
    if let Some(lines) = case["auth_list"].as_array() {
        // A listed name shows configuration, never a Go subscription.
        return if lines.len() == 1 && lines[0] == "0 credentials" {
            (
                Some(Auth::SignedOut),
                Billing::Unknown,
                vec![],
                signed_out(),
            )
        } else {
            (Some(Auth::Other), Billing::Unknown, vec![], None)
        };
    }
    if case["http_status"] == 403 {
        return (None, Billing::Unknown, vec![], Some("permission_denied"));
    }
    let meters = [
        ("rolling", Some(5 * 3600)),
        ("weekly", Some(7 * 86400)),
        ("monthly", None),
    ]
    .into_iter()
    .filter_map(|(name, seconds)| Some((case["usage"]["usage"].get(name)?, seconds)))
    .map(|(window, seconds)| meter(&window["percent"], seconds, iso(&window["resetsAt"])));
    (None, Billing::Unknown, meters.collect(), None)
}

fn signed_out() -> Option<&'static str> {
    Some("signed_out")
}

#[test]
fn every_recorded_response_reads_as_documented() {
    for (provider, text) in PROVIDERS {
        let fixture: Value = from_str(text).unwrap();
        let cases = fixture["cases"].as_object().unwrap();
        for needed in ["signed_out", "partial", "metered"] {
            assert!(cases.contains_key(needed), "{provider:?} lacks {needed}");
        }
        for (name, case) in cases {
            let (auth, billing, meters, error) = match provider {
                ProviderId::Codex => codex(case),
                ProviderId::ClaudeCode => claude_code(case),
                ProviderId::OpenCode => opencode_go(case),
            };
            let read =
                json!({ "auth": auth, "billing": billing, "meters": meters, "error": error });
            assert_eq!(read, case["expected"], "{provider:?} {name}");
        }
    }
}

#[test]
fn an_untested_version_is_still_read_but_never_started() {
    for (provider, text) in PROVIDERS {
        let fixture: Value = from_str(text).unwrap();
        let tested = fixture["provenance"]["cli_version"].as_str().unwrap();
        assert_eq!(
            compatibility(provider, Some(tested)).tested_version,
            tested,
            "the record and its fixtures describe different versions"
        );
        for version in [None, Some("0.0.1"), Some("999.0.0")] {
            let report = compatibility(provider, version);
            assert_eq!(report.discover.evidence, Evidence::Verified);
            let audited = compatibility(provider, Some(tested));
            for (now, then) in [
                (report.inspect, audited.inspect),
                (report.refresh, audited.refresh),
            ] {
                assert_eq!(now.may_read(), then.may_read());
                if now.may_read() {
                    assert_eq!(now.evidence, Evidence::Untested);
                    assert!(now.reason.starts_with("Not tested with this version."));
                }
            }
            assert_eq!(
                start_evidence(provider, version),
                StartEvidence::UntestedVersion
            );
            for support in [report.inspect, report.refresh, report.automatic_start] {
                assert!(!support.reason.is_empty() && !support.instead.is_empty());
            }
        }
    }
}

/// Changing this needs new evidence in `docs/providers`. Permission is apart
/// from it, and has its own test in the domain crate.
#[test]
fn no_provider_can_prove_what_a_start_needs() {
    for (provider, audited) in [
        (ProviderId::Codex, Evidence::Unknown),
        (ProviderId::ClaudeCode, Evidence::Unavailable),
        (ProviderId::OpenCode, Evidence::Unavailable),
    ] {
        let tested = Some(compatibility(provider, None).tested_version);
        let report = compatibility(provider, tested);
        assert_eq!(report.automatic_start.evidence, audited);
        assert_eq!(start_evidence(provider, tested), StartEvidence::Incomplete);
        let other = compatibility(provider, None).automatic_start;
        assert_eq!(other.evidence, Evidence::Unknown);
    }
}

#[test]
fn fixtures_hold_no_personal_data() {
    for (provider, text) in PROVIDERS {
        for private in ["@", "/home/", "/Users/", "C:\\", "sk-", "Bearer", "eyJ"] {
            assert!(!text.contains(private), "{provider:?} contains {private}");
        }
    }
}
