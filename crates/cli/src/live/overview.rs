//! Pure ratatui rendering for the live Overview tab.
use crate::{
    engine::LiveData,
    format::{
        format_age, format_clock, format_moment_with_zone, login_command, meter_freshness,
        meter_label, meter_reset, meter_usage, missing_reason, problem_with_next_step,
        provider_name, source_name,
    },
    live::text::{Theme, display_width, sanitize, sanitize_lines, truncate_width, wrap_line},
    schedule_format::{self, subscription_name},
    suggest,
};
use mms_domain::{
    Auth, Field, Freshness, Identity, Meter, Pool, Reading, Rule, Scope, Snapshot, Usage,
    UtcInstant, Window,
};
use mms_refresh::Subscription as RefreshSub;
use ratatui::{
    style::Style,
    text::{Line, Span},
};

const BAR_CELLS: usize = 16;

/// Returns true when the visible Overview has a live `<24h` countdown that
/// ticks every second.
pub fn has_live_seconds(data: &LiveData, now: UtcInstant) -> bool {
    data.subscriptions.subscriptions.iter().any(|sub| {
        let Some(snapshot) = &sub.snapshot else {
            return false;
        };
        let Field::Known(pools) = &snapshot.pools else {
            return false;
        };
        pools.iter().any(|pool| {
            let Field::Known(meters) = &pool.meters else {
                return false;
            };
            meters.iter().any(|meter| {
                let Field::Known(reset_at) = meter.reset_at else {
                    return false;
                };
                let left = (reset_at.value() - now.value()).whole_seconds();
                left > 0 && left < 86_400
            })
        })
    })
}

pub fn build_overview(
    data: &LiveData,
    now: UtcInstant,
    width: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let connected_pending: Vec<_> = data
        .setup
        .providers
        .iter()
        .filter(|p| {
            p.connected == Some(true)
                && !data
                    .subscriptions
                    .subscriptions
                    .iter()
                    .any(|s| s.provider == p.provider)
        })
        .collect();

    if data.subscriptions.subscriptions.is_empty() && connected_pending.is_empty() {
        lines.push(Line::styled("No connected subscriptions.", theme.heading()));
        for wrapped in wrap_line("Press 4 to open Settings and connect a provider.", width) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    } else {
        for (idx, sub) in data.subscriptions.subscriptions.iter().enumerate() {
            if idx > 0 {
                lines.push(Line::raw(""));
            }
            push_subscription(&mut lines, sub, now, data.zone.as_deref(), width, theme);
        }
        for (idx, pending) in connected_pending.iter().enumerate() {
            if idx > 0 || !data.subscriptions.subscriptions.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::from(vec![
                Span::styled(provider_name(pending.provider), theme.heading()),
                Span::styled("  · Reading...", theme.muted()),
            ]));
        }
    }

    lines.push(Line::raw(""));
    push_next_planned(&mut lines, data, width, theme);

    if !data.suggestions.waiting.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::styled("While you wait", theme.heading()));
        let text = suggest::format_suggestions(&data.suggestions, data.zone.as_deref());
        push_plain_block(&mut lines, &text, width, Style::default());
    }

    if !data.notices.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            "Open reminders (←→ select · d dismiss shown reminder)",
            theme.notice(),
        ));
        for (idx, notice) in data.notices.iter().enumerate() {
            let when = sanitize(&format_moment_with_zone(
                &notice.at,
                &notice.zone,
                data.zone.as_deref(),
            ));
            let text = sanitize(&notice.text);
            let provider = provider_name(notice.provider);
            let account = sanitize(&crate::format::text_field(&notice.label));
            let line = format!(
                "  {}. {provider} · {account} · {when}  {text} {}",
                idx + 1,
                notice.instead
            );
            for wrapped in wrap_line(&line, width) {
                lines.push(Line::raw(wrapped));
            }
        }
    }

    lines
}

fn push_subscription(
    lines: &mut Vec<Line<'static>>,
    sub: &RefreshSub,
    now: UtcInstant,
    zone: Option<&str>,
    width: usize,
    theme: Theme,
) {
    let provider = provider_name(sub.provider);
    let Some(snapshot) = &sub.snapshot else {
        lines.push(Line::from(vec![
            Span::styled(provider, theme.heading()),
            Span::styled(
                if sub.problem.is_none() {
                    "  · Reading..."
                } else {
                    ""
                },
                theme.muted(),
            ),
        ]));
        if let Some(problem) = sub.problem {
            push_problem(lines, sub.provider, problem, width, theme);
        }
        return;
    };

    let mut meta_parts: Vec<String> = Vec::new();
    if let Field::Known(plan) = &snapshot.plan {
        let clean = sanitize(plan);
        if !clean.is_empty() {
            meta_parts.push(clean);
        }
    }
    if let Field::Known(label) = &snapshot.label {
        let clean = sanitize(label);
        if !clean.is_empty() {
            meta_parts.push(clean);
        }
    }

    let age_text = snapshot_age(snapshot, now);
    let source = source_name(&snapshot.source);
    let right = match age_text {
        Some(age) => format!("{age} · {source}"),
        None => source.to_owned(),
    };

    let meta_joined = if meta_parts.is_empty() {
        String::new()
    } else {
        format!(" · {}", meta_parts.join(" · "))
    };
    let prov_w = display_width(provider);
    let right_w = display_width(&right);

    if prov_w + display_width(&meta_joined) + 2 + right_w <= width {
        let gap = width - prov_w - display_width(&meta_joined) - right_w;
        lines.push(Line::from(vec![
            Span::styled(provider, theme.heading()),
            Span::raw(meta_joined),
            Span::raw(" ".repeat(gap)),
            Span::styled(right, theme.muted()),
        ]));
    } else if prov_w + 2 + right_w < width {
        let avail_meta = width - prov_w - 2 - right_w;
        let clipped_meta = truncate_width(&meta_joined, avail_meta);
        let gap = width.saturating_sub(prov_w + display_width(&clipped_meta) + right_w);
        lines.push(Line::from(vec![
            Span::styled(provider, theme.heading()),
            Span::raw(clipped_meta),
            Span::raw(" ".repeat(gap)),
            Span::styled(right, theme.muted()),
        ]));
    } else {
        let clipped = truncate_width(&format!("{provider}{meta_joined}"), width);
        lines.push(Line::styled(clipped, theme.heading()));
        lines.push(Line::styled(
            truncate_width(&format!("  {right}"), width),
            theme.muted(),
        ));
    }

    if matches!(snapshot.auth, Field::Known(Auth::SignedOut)) {
        let msg = format!(
            "  [SIGNED OUT] Sign in with `{}`, then press r to retry.",
            login_command(sub.provider)
        );
        for wrapped in wrap_line(&msg, width) {
            lines.push(Line::styled(wrapped, theme.alert()));
        }
    }

    if let Some(problem) = sub.problem {
        push_problem(lines, sub.provider, problem, width, theme);
    }

    if !sub.held.is_empty() {
        lines.push(Line::styled("  Identity unverified", theme.muted()));
    }

    match &snapshot.pools {
        Field::Missing(reason) => {
            let msg = format!("  Limits: missing ({})", missing_reason(*reason));
            for wrapped in wrap_line(&msg, width) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
        }
        Field::Known(pools) if pools.is_empty() => {
            lines.push(Line::styled("  Limits: none", theme.muted()));
        }
        Field::Known(pools) => {
            let multi = pools.len() > 1;
            let held_shown = !sub.held.is_empty();
            for (index, pool) in pools.iter().enumerate() {
                push_pool(
                    lines, pool, index, multi, held_shown, now, zone, width, theme,
                );
            }
        }
    }
}

fn push_problem(
    lines: &mut Vec<Line<'static>>,
    provider: mms_domain::ProviderId,
    problem: mms_refresh::Problem,
    width: usize,
    theme: Theme,
) {
    let (desc, next_step) = problem_with_next_step(provider, problem);
    let problem_line = format!("  [PROBLEM] {}", sanitize(&desc));
    for wrapped in wrap_line(&problem_line, width) {
        lines.push(Line::styled(wrapped, theme.alert()));
    }
    let next_line = format!("  Next: {}", sanitize(&next_step));
    for wrapped in wrap_line(&next_line, width) {
        lines.push(Line::styled(wrapped, theme.warn()));
    }
}

#[allow(clippy::too_many_arguments)]
fn push_pool(
    lines: &mut Vec<Line<'static>>,
    pool: &Pool,
    index: usize,
    multi: bool,
    held_shown: bool,
    now: UtcInstant,
    zone: Option<&str>,
    width: usize,
    theme: Theme,
) {
    if multi {
        let note = if pool.identity == Identity::Unresolved && !held_shown {
            " (identity unverified)"
        } else {
            ""
        };
        lines.push(Line::styled(
            format!("  Pool {}{note}:", index + 1),
            theme.muted(),
        ));
    } else if pool.identity == Identity::Unresolved && !held_shown {
        lines.push(Line::styled("  Identity unverified", theme.muted()));
    }

    let indent = if multi { "    " } else { "  " };
    match &pool.meters {
        Field::Missing(reason) => {
            let msg = format!("{indent}Limits: missing ({})", missing_reason(*reason));
            for wrapped in wrap_line(&msg, width) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
        }
        Field::Known(meters) if meters.is_empty() => {
            lines.push(Line::styled(format!("{indent}Limits: none"), theme.muted()));
        }
        Field::Known(meters) => {
            for meter in meters {
                push_meter(lines, indent, meter, now, zone, width, theme);
            }
        }
    }
}

fn push_meter(
    lines: &mut Vec<Line<'static>>,
    indent: &str,
    meter: &Meter,
    now: UtcInstant,
    zone: Option<&str>,
    width: usize,
    theme: Theme,
) {
    let raw_label = sanitize(&meter_label(meter));
    let label_col = 14usize;
    let label_display = if display_width(&raw_label) > label_col {
        truncate_width(&raw_label, label_col)
    } else {
        let pad = label_col - display_width(&raw_label);
        format!("{raw_label}{}", " ".repeat(pad))
    };

    let stale = !matches!(meter.freshness, Freshness::Fresh)
        || matches!(meter.reset_at, Field::Known(at) if at.value() <= now.value());
    let mut exhausted = meter.window() == Window::Exhausted;
    let mut left = "Remaining capacity not reported".to_owned();
    let mut row1: Vec<Span<'static>> = vec![
        Span::raw(indent.to_owned()),
        Span::styled(label_display, Style::default()),
        Span::raw(" "),
    ];

    match &meter.reading {
        Field::Known(Reading {
            usage: Usage::Percentage { used, .. },
            ..
        }) => {
            let pct = used.value();
            let (filled, empty) = bar_segments(pct);
            row1.push(Span::styled("[", theme.muted()));
            row1.push(Span::styled(filled, theme.bar_fill(pct, stale)));
            row1.push(Span::styled(empty, theme.muted()));
            row1.push(Span::styled("]", theme.muted()));
            let pct_label = if pct.fract() == 0.0 {
                format!(" {pct:>3.0}% used")
            } else {
                format!(" {pct:>4.1}% used")
            };
            row1.push(Span::raw(pct_label));
            left = format!("{:.1}% remaining", 100.0 - pct);
            exhausted |= pct >= 100.0;
            if !stale && !exhausted && pct >= 85.0 {
                row1.push(Span::styled(" [HIGH]", theme.warn()));
            }
        }
        other => {
            if let Field::Known(Reading {
                usage: Usage::Native { units, .. },
                ..
            }) = other
                && let Field::Known(limit) = units.limit
            {
                left = format!(
                    "{} remaining",
                    (limit.value() - units.used.value()).max(0.0)
                );
            }
            let text = sanitize(&meter_usage(other));
            let avail = width.saturating_sub(indent.len() + label_col + 1);
            row1.push(Span::styled(truncate_width(&text, avail), theme.muted()));
        }
    }

    if let Some(fresh_tag) = short_freshness_tag(&meter.freshness) {
        row1.push(Span::styled(format!(" [{fresh_tag}]"), theme.warn()));
    }
    lines.push(Line::from(row1));

    if stale {
        left = "Current capacity unknown".into();
    } else if exhausted {
        left = "Exhausted. Further use may draw on paid credits.".into();
    }
    let scope = match &meter.scope {
        Field::Known(Scope::Account) => "Account".to_owned(),
        Field::Known(Scope::Workspace) => "Workspace".to_owned(),
        Field::Known(Scope::Shared) => "Shared".to_owned(),
        Field::Known(Scope::ModelGroup(name)) => format!("Model group {}", sanitize(name)),
        Field::Missing(_) => "Scope not reported".into(),
    };
    let rule = match meter.rule {
        Field::Known(Rule::FirstUse) => "First use",
        Field::Known(Rule::Fixed) => "Fixed",
        Field::Known(Rule::Rolling) => "Rolling",
        _ => "Reset rule not reported",
    };
    let seen = match meter.observed_at {
        Field::Known(at) => format_clock(at, zone),
        _ => "unknown time".into(),
    };
    let reset_text = meter_reset(&meter.reset_at, now, zone, true);
    let detail = match meter_freshness(&meter.freshness) {
        Some(note) => format!("{reset_text} · {}", sanitize(&note)),
        None => reset_text,
    };
    let sub_indent = format!("{indent}{}", " ".repeat(label_col + 1));
    for (text, style) in [
        (
            format!("{scope} · {left}"),
            if exhausted && !stale {
                theme.alert()
            } else {
                theme.muted()
            },
        ),
        (detail, if stale { theme.warn() } else { theme.muted() }),
        (
            format!("{rule} · {} · Supplied {seen}", source_name(&meter.source)),
            theme.muted(),
        ),
    ] {
        lines.extend(
            wrap_line(&format!("{sub_indent}{text}"), width)
                .into_iter()
                .map(|s| Line::styled(s, style)),
        );
    }
}

fn bar_segments(percent: f64) -> (String, String) {
    let clamped = percent.clamp(0.0, 100.0);
    let filled = ((clamped * BAR_CELLS as f64) / 100.0).round() as usize;
    let filled = filled.min(BAR_CELLS);
    ("█".repeat(filled), "░".repeat(BAR_CELLS - filled))
}

fn short_freshness_tag(freshness: &Freshness) -> Option<&'static str> {
    match freshness {
        Freshness::Fresh => None,
        Freshness::Stale(_) => Some("STALE"),
        Freshness::Unavailable(_) => Some("UNAVAILABLE"),
    }
}

fn snapshot_age(snapshot: &Snapshot, now: UtcInstant) -> Option<String> {
    let Field::Known(pools) = &snapshot.pools else {
        return None;
    };
    let latest = pools
        .iter()
        .filter_map(|pool| match &pool.meters {
            Field::Known(meters) => Some(meters.iter()),
            Field::Missing(_) => None,
        })
        .flatten()
        .filter_map(|meter| match meter.observed_at {
            Field::Known(at) => Some(at),
            Field::Missing(_) => None,
        })
        .max_by_key(|at| at.value())?;
    Some(format_age(latest, now))
}

fn push_next_planned(lines: &mut Vec<Line<'static>>, data: &LiveData, width: usize, theme: Theme) {
    lines.push(Line::styled("Next planned request", theme.heading()));
    if !data.schedule_view.readable {
        for wrapped in wrap_line(
            "  Saved schedules can't be read. Scheduling is paused until storage is readable.",
            width,
        ) {
            lines.push(Line::styled(wrapped, theme.alert()));
        }
        return;
    }

    let earliest_req = data
        .schedule_view
        .subscriptions
        .iter()
        .filter_map(|sub| {
            let saved = sub.saved.as_ref()?;
            let next = saved.next.as_ref()?;
            Some((sub, saved, next))
        })
        .min_by_key(|(_, _, next)| next.request.at.value());

    let earliest_rem = data
        .schedule_view
        .subscriptions
        .iter()
        .filter_map(|sub| {
            let saved = sub.saved.as_ref()?;
            let reminder = saved.reminder.as_ref().filter(|r| r.on)?;
            let next = reminder.next.as_ref()?;
            Some((sub, next))
        })
        .min_by_key(|(_, next)| next.at.value());

    match earliest_req {
        Some((sub, saved, next)) => {
            let name = sanitize(&subscription_name(sub));
            let when = sanitize(&format_moment_with_zone(
                &next.request,
                &sub.form.zone,
                data.zone.as_deref(),
            ));
            let state = if data.pause.is_paused() {
                "paused"
            } else if saved.enabled {
                "automatic sending on"
            } else {
                "automatic sending off"
            };
            let line = format!("  {name}: {when} ({state})");
            for wrapped in wrap_line(&line, width) {
                lines.push(Line::raw(wrapped));
            }
        }
        None => {
            let saved_sub = data
                .schedule_view
                .subscriptions
                .iter()
                .find_map(|sub| sub.saved.as_ref().map(|saved| (sub, saved)));
            if let Some((sub, saved)) = saved_sub {
                let reason = sanitize(&schedule_format::no_next_request_reason(saved));
                let name = sanitize(&subscription_name(sub));
                let text = format!("  None in the next workdays ({name}: {reason})");
                for wrapped in wrap_line(&text, width) {
                    lines.push(Line::styled(wrapped, theme.muted()));
                }
            } else if !data.schedule_view.subscriptions.is_empty() {
                for wrapped in wrap_line(
                    "  No schedules yet. Press 2, then Enter to create a schedule.",
                    width,
                ) {
                    lines.push(Line::styled(wrapped, theme.muted()));
                }
            } else if data
                .setup
                .providers
                .iter()
                .any(|p| p.connected == Some(true))
            {
                for wrapped in wrap_line("  No schedules yet. Press 2 to open Schedule.", width) {
                    lines.push(Line::styled(wrapped, theme.muted()));
                }
            } else {
                for wrapped in wrap_line(
                    "  No schedules yet. Press 4 to open Settings and connect a provider first.",
                    width,
                ) {
                    lines.push(Line::styled(wrapped, theme.muted()));
                }
            }
        }
    }

    if let Some((sub, when)) = earliest_rem {
        let name = sanitize(&subscription_name(sub));
        let moment = sanitize(&format_moment_with_zone(
            when,
            &sub.form.zone,
            data.zone.as_deref(),
        ));
        let line = format!("  Next reminder ({name}): {moment}");
        for wrapped in wrap_line(&line, width) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    }
}

fn push_plain_block(lines: &mut Vec<Line<'static>>, text: &str, width: usize, style: Style) {
    for raw in sanitize_lines(text) {
        if raw.is_empty() {
            lines.push(Line::raw(""));
        } else {
            for wrapped in wrap_line(&raw, width) {
                lines.push(Line::styled(wrapped, style));
            }
        }
    }
}
