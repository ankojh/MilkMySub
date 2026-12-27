//! Example of an adapter that only reads, for a provider without a five-hour
//! period. See docs/providers/adding-a-provider.md. It lives in a test, so the
//! app never contains it. The provider, its answer and the account are made up.
mod common;

use common::{Home, starts};
use mms_domain::{
    AccountId, AccountRef, AllowanceId, Auth, Billing, Field, Freshness, Identity, Installation,
    InstallationId, Meter, MeterId, Missing, Native, Period, Permission, Pool, ProviderId, Reading,
    Rule, Schedule, Scope, Snapshot, Source, StartEvidence, Unit, Usage, UtcInstant, Version,
    Window, WorkspaceId,
    adapter::{
        Adapter, AdapterError, Capabilities, Inspection, Outcome, Receipt, Request, WallClock,
    },
    testing::{FakeClock, check_read_only},
};
use mms_providers::{Call, Catalog, Found, Operation, run};
use mms_refresh::{Ledger, Refresher};
use mms_scheduler::decide::{
    Blocked, Decision, Input, MAX_AGE, Pause, Planned, Reason, Reserve, decide,
};
use mms_storage::Store;
use serde::Deserialize;
use serde_json::{Value, json, to_value};
use std::{
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};
use time::macros::date;
use uuid::Uuid;

/// Borrowed. A real provider gets its own ID, which is a decision for the app
/// and not for an example.
const SLOT: ProviderId = ProviderId::Codex;
const NOW: &str = "2026-01-01T00:00:00Z";

struct MonitorOnly {
    catalog: Arc<Catalog>,
    clock: Arc<FakeClock>,
}

/// What the made-up CLI prints. A change in it must fail, not pass unseen.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    account: String,
    plan: String,
    weekly: Limit,
    monthly: Limit,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    percent_used: f64,
    resets_at: UtcInstant,
    credits: Option<Credits>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credits {
    used: f64,
    included: f64,
}

/// Always the same for the same text, and does not show it.
fn local(text: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_OID, text.as_bytes())
}

fn meter(period: Period, limit: Limit, now: UtcInstant) -> Outcome<Meter> {
    let unreadable = |_| AdapterError::IncompatibleCli;
    let native = match limit.credits {
        Some(credits) => Field::Known(Native {
            unit: Unit::Credits,
            used: credits.used.try_into().map_err(unreadable)?,
            limit: Field::Known(credits.included.try_into().map_err(unreadable)?),
        }),
        None => Field::Missing(Missing::NotReported),
    };
    Ok(Meter {
        id: MeterId(local(&format!("{period:?}"))),
        source: Field::Known(Source::Cli),
        observed_at: Field::Known(now),
        freshness: Freshness::Fresh,
        period: Field::Known(period),
        scope: Field::Known(Scope::Account),
        rule: Field::Known(Rule::Fixed),
        duration_seconds: Field::Missing(Missing::NotReported),
        reset_at: Field::Known(limit.resets_at),
        reading: Field::Known(Reading {
            usage: Usage::Percentage {
                used: limit.percent_used.try_into().map_err(unreadable)?,
                native,
            },
            // The CLI does not say, and a percentage does not show it.
            window: Window::Unknown,
        }),
    })
}

fn installation(found: Found) -> Installation {
    let missing = Field::Missing(Missing::NotReported);
    Installation {
        id: InstallationId(found.id),
        provider: SLOT,
        cli_version: found.version.map_or(missing, Field::Known),
    }
}

impl Adapter for MonitorOnly {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            discover: true,
            inspect: true,
            refresh: true,
            execute: false,
            link: false,
        }
    }

    fn discover(&self) -> Outcome<Vec<Installation>> {
        let found = self.catalog.discover(SLOT, &|| false);
        Ok(found.into_iter().map(installation).collect())
    }

    fn inspect(&self, id: InstallationId) -> Outcome<Inspection> {
        let unusable = |_| AdapterError::IncompatibleCli;
        let executable = self.catalog.executable(SLOT).map_err(unusable)?;
        // Another installation can have another sign-in, so only this one.
        let found = self.catalog.discover(SLOT, &|| false).into_iter();
        let mut used = found.filter(|found| found.in_use).map(installation);
        let installation = used.find(|used| used.id == id);
        let installation = installation.ok_or(AdapterError::IncompatibleCli)?;
        let call = Call {
            operation: Operation::ReadAccount,
            args: &["auth".into(), "list".into()],
            input: b"",
            timeout: Duration::from_secs(10),
            max_output: 64 * 1024,
        };
        let (output, _) = run(&executable, &call, &|| false);
        let output = output.map_err(|_| AdapterError::IncompatibleCli)?;
        if output.code != Some(0) {
            return Err(AdapterError::IncompatibleCli);
        }
        let answer: Answer =
            serde_json::from_slice(&output.stdout).map_err(|_| AdapterError::IncompatibleCli)?;
        let now = self.clock.now();
        let account = AccountRef {
            billing_account: AccountId(local(&answer.account)),
            workspace: WorkspaceId(local(&answer.account)),
        };
        let meters = vec![
            meter(Period::Weekly, answer.weekly, now)?,
            meter(Period::Monthly, answer.monthly, now)?,
        ];
        Ok(Snapshot {
            version: Version::V1,
            installation,
            source: Field::Known(Source::Cli),
            observed_at: Field::Known(now),
            account: Field::Known(account),
            label: Field::Missing(Missing::NotReported),
            plan: Field::Known(answer.plan),
            auth: Field::Known(Auth::Subscription),
            billing: Field::Known(Billing::Subscription),
            pools: Field::Known(vec![Pool {
                allowance: AllowanceId(local("plan")),
                identity: Identity::Verified,
                meters: Field::Known(meters),
            }]),
        }
        .into())
    }

    fn refresh(&self, id: InstallationId, account: AccountRef) -> Outcome<Inspection> {
        let read = self.inspect(id)?;
        if read.snapshot.account != Field::Known(account) {
            return Err(AdapterError::AccountChanged);
        }
        Ok(read)
    }

    fn execute(&self, _: Request<'_>) -> Outcome<Receipt> {
        Err(AdapterError::Unsupported)
    }
}

fn at(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}

/// `src/Overview.test.tsx` shows the recorded file. To update it after a
/// change on purpose, run this test with `MMS_UPDATE_FIXTURES=1`.
#[test]
fn a_provider_without_a_five_hour_period_is_shown_but_never_started() {
    let home = Home::new();
    let cli = home.install(".local/bin/codex");
    let answer = include_str!("../../../fixtures/providers/monitor-only-example.json");
    fs::write(cli.with_extension("auth"), format!("0\n{answer}")).unwrap();
    let clock = Arc::new(FakeClock::new(at(NOW)));
    let adapter = Arc::new(MonitorOnly {
        catalog: Arc::new(home.catalog()),
        clock: clock.clone(),
    });
    check_read_only(&*adapter);

    // Through the same refresh as every provider.
    let profile = home.path.join("profile");
    fs::create_dir(&profile).unwrap();
    let ledger: Ledger = Arc::new(Mutex::new(Ok(Store::open(&profile).unwrap())));
    let refresher = Refresher::new(vec![(SLOT, adapter)], ledger, clock, |_| {});
    refresher.switch(SLOT, true).unwrap().wait();
    let subscriptions = refresher.subscriptions();
    let mut sent = to_value(&subscriptions).unwrap();
    // This depends on the folder.
    let id = sent.pointer_mut("/subscriptions/0/snapshot/installation/id");
    *id.unwrap() = json!("00000000-0000-4000-8000-000000000001");
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/monitor-only-v1.json"
    );
    if std::env::var_os("MMS_UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&sent).unwrap() + "\n";
        fs::write(path, text).unwrap();
    }
    let recorded: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(sent, recorded);

    // Nothing else is in the way, so the missing period alone stops a start.
    let snapshot = subscriptions.subscriptions[0].snapshot.as_ref().unwrap();
    let pool = snapshot.confirmed_pool(0).unwrap();
    let decision = decide(&Input {
        now: at(NOW),
        planned: Planned {
            provider: SLOT,
            pool,
            revision: 1,
            start: at(NOW),
            deadline: at("2026-01-01T00:30:00Z"),
        },
        permission: Permission::fake(SLOT),
        evidence: StartEvidence::Verified,
        consent: Some(1),
        pause: Pause::combined(Some(false), Some(false)),
        taken: Some(false),
        reading: Ok(snapshot),
        max_age: MAX_AGE,
        reserve: Reserve::new(10).unwrap(),
    });
    let missing = Blocked {
        permission: None,
        reasons: vec![Reason::NoShortWindow],
    };
    assert_eq!(decision, Decision::Skip(missing));
    let Field::Known(pools) = &snapshot.pools else {
        panic!();
    };
    let plan = mms_scheduler::plan(
        &mms_scheduler::Input {
            schedule: &Schedule {
                revision: 1,
                zone: "UTC".into(),
                weekdays: 0b111_1111,
                start_minute: 9 * 60,
                end_minute: 17 * 60,
            },
            breaks: &[],
            start: mms_scheduler::Start::Manual { minute: 7 * 60 },
            active_minutes: None,
            meters: &pools[0].meters,
            now: at(NOW),
        },
        date!(2026 - 01 - 01),
    );
    assert_eq!(plan.err(), Some(mms_scheduler::Reason::NoShortWindow));

    // Only version checks and account reads. The fake CLI records every send.
    assert!(starts(&cli) > 0);
    assert!(!cli.with_extension("sent").exists());
}
