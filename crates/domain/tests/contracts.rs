use mms_domain::{adapter::*, testing::*, *};
use serde_json::{Value, from_value, json, to_value};
use std::{sync::atomic::Ordering, time::Duration};
use uuid::Uuid;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap()
}

fn snapshot(name: &str) -> Snapshot {
    from_value(fixtures()[name].take()).unwrap()
}

fn meter(name: &str) -> Meter {
    from_value(fixtures()[name]["pools"]["known"][0]["meters"]["known"][0].take()).unwrap()
}

#[test]
fn v1_round_trip() {
    for (case, value) in fixtures().as_object().unwrap() {
        let parsed: Snapshot = from_value(value.clone()).unwrap();
        assert_eq!(&to_value(parsed).unwrap(), value, "{case}");
    }
    let mut future = fixtures()["multi_pool"].take();
    future["version"] = json!("v2");
    assert!(from_value::<Snapshot>(future).is_err());
}

#[test]
fn validated_values() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.1, 100.1] {
        assert!(Percentage::try_from(v).is_err());
    }
    for v in [0.0, 100.0] {
        assert_eq!(Percentage::try_from(v).unwrap().value(), v);
    }
    for bad in [
        "2026-02-29T00:00:00Z",
        "2024-01-01T11:59:60Z",
        "2025-01-01T24:00:00Z",
        "2025-01-01T01:00:00+01:00",
        "yesterday",
    ] {
        assert!(UtcInstant::try_from(bad.to_owned()).is_err(), "{bad}");
    }
    let base = to_value(meter("multi_pool")).unwrap();
    for (pointer, bad) in [
        ("/duration_seconds/known", json!(0)),
        ("/duration_seconds/known", json!(-1)),
        ("/reading/known/usage/percentage/used", json!(101)),
        (
            "/reading/known/usage/percentage/native/known/used",
            json!(-1),
        ),
        (
            "/reading/known/usage/percentage/native/known/unit",
            json!("hours"),
        ),
        ("/reset_at/known", json!("tomorrow")),
    ] {
        let mut v = base.clone();
        *v.pointer_mut(pointer).unwrap() = bad;
        assert!(from_value::<Meter>(v).is_err(), "{pointer}");
    }
}

#[test]
fn identity_is_scoped_and_independent_of_installation_and_label() {
    let a = snapshot("multi_pool");
    let mut b = a.clone();
    b.installation.provider = ProviderId::OpenCode;
    b.installation.id = InstallationId(Uuid::from_u128(99));
    let shared = a.confirmed_pool(0).unwrap();
    assert_eq!(b.confirmed_pool(0), Some(shared));
    assert_ne!(a.confirmed_pool(1).unwrap(), shared);
    let mut account = shared.account;
    account.billing_account = AccountId(Uuid::from_u128(100));
    b.account = Field::Known(account);
    assert_eq!(a.label, b.label);
    assert_ne!(b.confirmed_pool(0).unwrap(), shared);
    b.account = Field::Known(AccountRef {
        workspace: WorkspaceId(Uuid::from_u128(101)),
        ..shared.account
    });
    assert_ne!(b.confirmed_pool(0).unwrap(), shared);
    b.account = a.account.clone();
    let Field::Known(pools) = &mut b.pools else {
        panic!()
    };
    pools[0].identity = Identity::Unresolved;
    assert_eq!(b.confirmed_pool(0), None);
}

#[test]
fn missing_and_zero_do_not_prove_inactivity() {
    for case in ["missing_usage", "no_reset"] {
        let m = meter(case);
        assert_eq!(m.window(), Window::Unknown);
        assert!(!m.has_inactive_evidence());
    }
    let mut m = meter("no_reset");
    let Field::Known(reading) = &mut m.reading else {
        panic!()
    };
    reading.window = Window::Inactive;
    assert!(m.has_inactive_evidence());
    m.freshness = Freshness::Stale(Missing::Expired);
    assert!(!m.has_inactive_evidence());
}

#[test]
fn fake_operations_are_independent_and_never_send_on_read() {
    let mut fake = FakeProvider::new(snapshot("missing_usage"));
    let pool = fake.snapshot.confirmed_pool(0).unwrap();
    let id = fake.discover().unwrap()[0].id;
    assert_eq!(fake.inspect(id).unwrap().snapshot, fake.snapshot);
    let refreshed = fake.refresh(id, pool.account).unwrap();
    assert_eq!(refreshed.snapshot, fake.snapshot);
    fake.refresh_result = Some(Err(AdapterError::Timeout));
    assert_eq!(fake.refresh(id, pool.account), Err(AdapterError::Timeout));
    assert_eq!(fake.refreshes.load(Ordering::Relaxed), 2);
    let request = || Request {
        installation: id,
        pool,
        message: "fixture",
        until: UtcInstant::try_from("2026-01-01T00:01:00Z".to_owned()).unwrap(),
        timeout_ms: 100.try_into().unwrap(),
        max_output_bytes: 64.try_into().unwrap(),
        cancelled: &|| false,
    };
    assert_eq!(fake.execute(request()), Err(AdapterError::Unsupported));
    fake.capabilities.execute = true;
    fake.receipt = Ok(Receipt::Accepted { reset_at: None });
    assert_eq!(
        fake.execute(Request {
            cancelled: &|| true,
            ..request()
        }),
        Err(AdapterError::Cancelled)
    );
    assert_eq!(fake.requests.load(Ordering::Relaxed), 0);
    fake.snapshot = snapshot("multi_pool");
    assert_eq!(
        fake.execute(request()),
        Ok(Receipt::Accepted { reset_at: None })
    );
    assert_eq!(fake.requests.load(Ordering::Relaxed), 1);
    fake.receipt = Err(AdapterError::Timeout);
    assert_eq!(fake.execute(request()), Err(AdapterError::Timeout));
    assert_eq!(fake.requests.load(Ordering::Relaxed), 1);
    fake.receipt = Ok(Receipt::Uncertain);
    assert_eq!(fake.execute(request()), Ok(Receipt::Uncertain));
    assert_eq!(fake.requests.load(Ordering::Relaxed), 2);
}

#[test]
fn the_fake_passes_the_contract_for_read_only_adapters() {
    let fake = FakeProvider::new(snapshot("multi_pool"));
    check_read_only(&fake);
    assert_eq!(fake.requests.load(Ordering::Relaxed), 0);
}

#[test]
fn timer_survives_wall_clock_changes() {
    let instant = |s: &str| UtcInstant::try_from(s.to_owned()).unwrap();
    let clock = FakeClock::new(instant("2026-01-02T00:00:00Z"));
    clock.advance_timer(Duration::from_secs(5));
    let earlier = instant("2026-01-01T00:00:00Z");
    clock.set_wall(earlier);
    assert_eq!(clock.now(), earlier);
    assert_eq!(clock.elapsed(), Duration::from_secs(5));
}

#[test]
fn a_message_is_one_short_line_and_never_shows_in_debug_output() {
    use mms_domain::{BadMessage, Message};
    let message = |text: &str| Message::try_from(text.to_owned());
    assert_eq!(message("  hi \n").unwrap().as_str(), "hi");
    for text in ["", "   ", "\n\t"] {
        assert_eq!(message(text), Err(BadMessage::Empty));
    }
    for text in [
        "a\nb",
        "a\rb",
        "a\tb",
        "a\0b",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{2029}b",
    ] {
        assert_eq!(message(text), Err(BadMessage::NotOneLine));
    }
    // Code points count, not bytes or what looks like one character.
    assert!(message(&"é".repeat(120)).is_ok());
    assert_eq!(message(&"é".repeat(121)), Err(BadMessage::TooLong));
    let family = "👨\u{200d}👩\u{200d}👧";
    assert!(message(&family.repeat(24)).is_ok());
    assert_eq!(message(&family.repeat(25)), Err(BadMessage::TooLong));
    let shown = format!("{:?}", message("PRIVATE_MARKER"));
    assert!(!shown.contains("PRIVATE"));
    assert!(serde_json::from_str::<Message>(r#""a\nb""#).is_err());
}
