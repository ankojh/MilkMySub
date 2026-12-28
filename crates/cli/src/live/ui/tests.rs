use super::*;
use crate::engine::{DEFAULT_ACTIVITY_LIMIT, SetupSnapshot};
use mms_dispatch::{Suggestions, View};
use mms_domain::{ProviderId, Snapshot, UtcInstant, Version};
use mms_refresh::{Subscription as RefreshSub, Subscriptions};
use mms_storage::Filter;
use ratatui::{Terminal, backend::TestBackend};
use std::time::Duration;

#[test]
fn overview_at_80x24_shows_both_limits_reset_and_pause_state() {
    let now = UtcInstant::try_from("2026-12-27T12:00:00Z".to_owned()).expect("now");
    let short_reset = now.after(Duration::from_secs(2 * 3600 + 15 * 60 + 4));
    let weekly_reset = now.after(Duration::from_secs(3 * 86_400 + 4 * 3600));

    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "version": "v1",
        "installation": {
            "id": "00000000-0000-4000-8000-000000000001",
            "provider": "codex",
            "cli_version": { "known": "1.0.0" }
        },
        "source": { "known": "app_server" },
        "observed_at": { "known": String::from(now) },
        "account": {
            "known": {
                "billing_account": "00000000-0000-4000-8000-000000000002",
                "workspace": "00000000-0000-4000-8000-000000000003"
            }
        },
        "label": { "known": "work@example.com" },
        "plan": { "known": "Plus" },
        "auth": { "known": "chat_gpt" },
        "billing": { "known": "subscription" },
        "pools": {
            "known": [
                {
                    "allowance": "00000000-0000-4000-8000-000000000004",
                    "identity": "verified",
                    "meters": {
                        "known": [
                            {
                                "id": "00000000-0000-4000-8000-000000000005",
                                "source": { "known": "app_server" },
                                "observed_at": { "known": String::from(now) },
                                "freshness": "fresh",
                                "period": { "known": "short" },
                                "scope": { "known": "account" },
                                "rule": { "known": "first_use" },
                                "duration_seconds": { "known": 18000 },
                                "reset_at": { "known": String::from(short_reset) },
                                "reading": {
                                    "known": {
                                        "usage": {
                                            "percentage": {
                                                "used": 42.0,
                                                "native": { "missing": "not_reported" }
                                            }
                                        },
                                        "window": "active"
                                    }
                                }
                            },
                            {
                                "id": "00000000-0000-4000-8000-000000000006",
                                "source": { "known": "app_server" },
                                "observed_at": { "known": String::from(now) },
                                "freshness": "fresh",
                                "period": { "known": "weekly" },
                                "scope": { "known": "account" },
                                "rule": { "known": "rolling" },
                                "duration_seconds": { "known": 604800 },
                                "reset_at": { "known": String::from(weekly_reset) },
                                "reading": {
                                    "known": {
                                        "usage": {
                                            "percentage": {
                                                "used": 17.0,
                                                "native": { "missing": "not_reported" }
                                            }
                                        },
                                        "window": "active"
                                    }
                                }
                            }
                        ]
                    }
                }
            ]
        }
    }))
    .expect("fixture snapshot");

    let data = LiveData {
        queue: None,
        subscriptions: Subscriptions {
            version: Version::V1,
            revision: 1,
            subscriptions: vec![RefreshSub {
                provider: ProviderId::Codex,
                passive: false,
                snapshot: Some(snapshot),
                problem: None,
                held: vec![],
            }],
        },
        schedule_view: View {
            readable: true,
            unsaved: false,
            zone: Some("UTC".to_owned()),
            grace_minutes: 10,
            subscriptions: vec![],
            unplanned: vec![],
        },
        suggestions: Suggestions {
            waiting: vec![],
            available: vec![],
        },
        activity: None,
        activity_filter: Filter::default(),
        activity_limit: DEFAULT_ACTIVITY_LIMIT,
        notices: vec![],
        pause: PauseState::Paused,
        zone: Some("UTC".to_owned()),
        setup: SetupSnapshot::empty(),
        reminder_choices: None,
    };

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).expect("terminal");
    let mut ui = UiState::default();
    let theme = Theme { no_color: true };

    terminal
        .draw(|frame| draw(frame, &data, &mut ui, now, theme))
        .expect("draw");

    let buffer = terminal.backend().buffer();
    let mut screen = String::new();
    for y in 0..24 {
        for x in 0..80 {
            screen.push_str(buffer[(x, y)].symbol());
        }
        screen.push('\n');
    }

    assert!(screen.contains("Scheduling: paused"), "screen:\n{screen}");
    assert!(screen.contains("Codex"), "screen:\n{screen}");
    assert!(screen.contains("5-hour"), "screen:\n{screen}");
    assert!(screen.contains("42% used"), "screen:\n{screen}");
    assert!(screen.contains("Weekly"), "screen:\n{screen}");
    assert!(screen.contains("17% used"), "screen:\n{screen}");
    assert!(screen.contains("resets "), "screen:\n{screen}");
    assert!(screen.contains("in 2h 15m 4s"), "screen:\n{screen}");
    assert!(screen.contains("in 3d 4h 0m"), "screen:\n{screen}");
}
