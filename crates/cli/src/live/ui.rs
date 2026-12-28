//! Pure ratatui rendering for the live `mms` terminal app.
//!
//! Draws exclusively from an owned [`LiveData`] snapshot — never acquires the
//! ledger lock or calls `Schedules::view`, `suggestions`, or `activity`.
use crate::{
    activity,
    engine::{LiveData, PauseState},
    format::{
        format_age, format_clock, format_countdown, format_moment, login_command, meter_freshness,
        meter_label, meter_usage, missing_reason, problem_with_next_step, provider_name,
        source_name,
    },
    live::text::{Theme, display_width, sanitize, sanitize_lines, truncate_width, wrap_line},
    schedule_format::{self, subscription_name},
    suggest,
};
use mms_domain::{
    Auth, Field, Freshness, Identity, Meter, Pool, Reading, Snapshot, Usage, UtcInstant,
};
use mms_refresh::Subscription as RefreshSub;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
};

const MIN_WIDTH: u16 = 40;
const MIN_HEIGHT: u16 = 10;
const BAR_CELLS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Schedule,
    Activity,
}

impl Tab {
    pub const ALL: [Self; 3] = [Self::Overview, Self::Schedule, Self::Activity];

    pub fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Schedule => 1,
            Self::Activity => 2,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Schedule => "Schedule",
            Self::Activity => "Activity",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug)]
pub struct UiState {
    pub tab: Tab,
    scroll: [u16; 3],
    pub show_help: bool,
    pub note: Option<String>,
    pub page_height: u16,
    max_scroll: u16,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            tab: Tab::Overview,
            scroll: [0; 3],
            show_help: false,
            note: None,
            page_height: 18,
            max_scroll: 0,
        }
    }
}

impl UiState {
    pub fn scroll_offset(&self) -> u16 {
        self.scroll[self.tab.index()]
    }

    pub fn set_scroll(&mut self, value: u16) {
        self.scroll[self.tab.index()] = value.min(self.max_scroll);
    }

    pub fn scroll_by(&mut self, delta: i32) {
        let cur = i32::from(self.scroll_offset());
        let next = (cur + delta).clamp(0, i32::from(self.max_scroll)) as u16;
        self.scroll[self.tab.index()] = next;
    }

    pub fn scroll_top(&mut self) {
        self.scroll[self.tab.index()] = 0;
    }

    pub fn scroll_bottom(&mut self) {
        self.scroll[self.tab.index()] = self.max_scroll;
    }
}

/// Returns true when the visible Overview has a live `<24h` countdown that
/// ticks every second.
pub fn has_live_seconds(data: &LiveData, tab: Tab, now: UtcInstant) -> bool {
    if tab != Tab::Overview {
        return false;
    }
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

/// Renders one complete frame from `data` and `ui`.
pub fn draw(
    frame: &mut Frame<'_>,
    data: &LiveData,
    ui: &mut UiState,
    now: UtcInstant,
    theme: Theme,
) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        draw_too_small(frame, area, theme);
        return;
    }

    let has_notices = !data.notices.is_empty();
    let mut constraints = vec![
        Constraint::Length(1), // header
        Constraint::Length(1), // tabs
        Constraint::Length(1), // divider
    ];
    if has_notices {
        constraints.push(Constraint::Length(1)); // reminder strip on every tab
    }
    constraints.push(Constraint::Min(1)); // content
    constraints.push(Constraint::Length(1)); // footer

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let header_area = chunks[0];
    let tabs_area = chunks[1];
    let divider_area = chunks[2];
    let (notice_area, content_area, footer_area) = if has_notices {
        (Some(chunks[3]), chunks[4], chunks[5])
    } else {
        (None, chunks[3], chunks[4])
    };

    draw_header(frame, header_area, data, now, theme);
    draw_divider(frame, divider_area, theme);
    if let Some(area) = notice_area {
        draw_notice_strip(frame, area, data, theme);
    }

    let width = usize::from(content_area.width);
    let lines = match ui.tab {
        Tab::Overview => build_overview(data, now, width, theme),
        Tab::Schedule => build_schedule(data, width, theme),
        Tab::Activity => build_activity(data, width, theme),
    };

    let visible_rows = usize::from(content_area.height);
    let total_rows = lines.len();
    let max_scroll = total_rows
        .saturating_sub(visible_rows)
        .min(u16::MAX as usize) as u16;
    ui.max_scroll = max_scroll;
    ui.page_height = content_area.height.max(1);
    let scroll = ui.scroll_offset().min(max_scroll);
    ui.set_scroll(scroll);

    draw_tabs(
        frame,
        tabs_area,
        ui,
        scroll,
        total_rows,
        visible_rows,
        theme,
    );

    let paragraph = Paragraph::new(lines).scroll((scroll, 0));
    frame.render_widget(paragraph, content_area);

    draw_footer(frame, footer_area, data, theme);

    if ui.show_help {
        draw_help_popup(frame, area, theme);
    }
}

fn draw_too_small(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
    let msg = format!(
        "Terminal too small ({}x{}). Resize to at least {}x{} (80x24 recommended). Press q to quit.",
        area.width, area.height, MIN_WIDTH, MIN_HEIGHT
    );
    let wrapped: Vec<Line<'static>> = wrap_line(&msg, usize::from(area.width.max(1)))
        .into_iter()
        .map(|s| Line::styled(s, theme.warn()))
        .collect();
    frame.render_widget(Paragraph::new(wrapped), area);
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, data: &LiveData, now: UtcInstant, theme: Theme) {
    let (status_text, status_style) = match data.pause {
        PauseState::Running => ("Scheduling: running", theme.ok()),
        PauseState::Paused => ("Scheduling: paused", theme.warn()),
        PauseState::StoreUnavailable => ("Scheduling: paused (store unreadable)", theme.alert()),
    };
    let clock = sanitize(&format_clock(now, data.zone.as_deref()));

    let width = usize::from(area.width);
    let left_prefix = "MilkMySub  ";
    let left_len = display_width(left_prefix) + display_width(status_text);
    let clock_len = display_width(&clock);

    let mut spans = vec![Span::styled(left_prefix, theme.title())];
    if left_len + 2 + clock_len <= width {
        let gap = width - left_len - clock_len;
        spans.push(Span::styled(status_text, status_style));
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(clock, theme.muted()));
    } else {
        let avail = width.saturating_sub(display_width(left_prefix));
        spans.push(Span::styled(
            truncate_width(status_text, avail),
            status_style,
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_tabs(
    frame: &mut Frame<'_>,
    area: Rect,
    ui: &UiState,
    scroll: u16,
    total_rows: usize,
    visible_rows: usize,
    theme: Theme,
) {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used_width = 0usize;

    for (idx, tab) in Tab::ALL.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw("  "));
            used_width += 2;
        }
        let num = idx + 1;
        let active = *tab == ui.tab;
        let label = if active {
            format!("[{num} {}]", tab.title())
        } else {
            format!(" {num} {} ", tab.title())
        };
        used_width += display_width(&label);
        let style = if active {
            theme.active_tab()
        } else {
            theme.inactive_tab()
        };
        spans.push(Span::styled(label, style));
    }

    let right_text = if let Some(note) = &ui.note {
        Some((sanitize(note), theme.warn()))
    } else if total_rows > visible_rows {
        let start = usize::from(scroll) + 1;
        let end = (usize::from(scroll) + visible_rows).min(total_rows);
        Some((format!("lines {start}-{end}/{total_rows}"), theme.muted()))
    } else {
        None
    };

    let width = usize::from(area.width);
    if let Some((text, style)) = right_text
        && width > used_width + 2
    {
        let avail = width - used_width - 2;
        let clipped = truncate_width(&text, avail);
        let gap = width.saturating_sub(used_width + display_width(&clipped));
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(clipped, style));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_divider(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
    let rule = "─".repeat(usize::from(area.width));
    frame.render_widget(Paragraph::new(Line::styled(rule, theme.border())), area);
}

fn draw_notice_strip(frame: &mut Frame<'_>, area: Rect, data: &LiveData, theme: Theme) {
    let Some(oldest) = data.notices.first() else {
        return;
    };
    let count = data.notices.len();
    let prefix = if count > 1 {
        format!("REMINDER (1/{count}): ")
    } else {
        "REMINDER: ".to_owned()
    };
    let body = format!("{} {} [d dismiss]", sanitize(&oldest.text), oldest.instead);
    let width = usize::from(area.width);
    let prefix_w = display_width(&prefix);
    let rest = truncate_width(&body, width.saturating_sub(prefix_w));
    let line = Line::from(vec![Span::styled(prefix, theme.notice()), Span::raw(rest)]);
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, data: &LiveData, theme: Theme) {
    let pause_label = if data.pause.is_paused() {
        "resume"
    } else {
        "pause"
    };
    let mut parts: Vec<(&str, &str)> = vec![
        ("1-3/Tab", "tabs"),
        ("j/k", "scroll"),
        ("r", "refresh"),
        ("p", pause_label),
    ];
    if !data.notices.is_empty() {
        parts.push(("d", "dismiss"));
    }
    parts.push(("?", "help"));
    parts.push(("q", "quit"));

    let width = usize::from(area.width);
    let mut spans = Vec::new();
    let mut used = 0usize;
    for (idx, (key, desc)) in parts.iter().enumerate() {
        let sep = if idx == 0 { "" } else { "  " };
        let piece_w = sep.len() + key.len() + 1 + desc.len();
        if used + piece_w > width {
            break;
        }
        if !sep.is_empty() {
            spans.push(Span::raw(sep));
        }
        spans.push(Span::styled(*key, theme.key_hint()));
        spans.push(Span::styled(format!(" {desc}"), theme.muted()));
        used += piece_w;
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_help_popup(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
    let popup_w = area.width.clamp(36, 58);
    let popup_h = area.height.clamp(10, 16);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);

    let rows: [(&str, &str); 10] = [
        ("1 / 2 / 3", "Switch to Overview, Schedule, Activity"),
        ("Tab / Shift+Tab", "Next / previous tab"),
        ("Up/Down, j/k", "Scroll one line"),
        ("PgUp / PgDn", "Scroll half a page"),
        ("Home / End", "Jump to top / bottom"),
        ("r", "Read all connected providers now"),
        ("p", "Pause or resume scheduling"),
        ("d", "Dismiss oldest open reminder"),
        ("?", "Show or hide this help"),
        ("q / Ctrl+C", "Quit cleanly"),
    ];

    let inner_w = usize::from(popup_w.saturating_sub(2));
    let mut lines = Vec::with_capacity(rows.len() + 2);
    for (key, desc) in rows {
        let padded = format!(" {key:<16} ");
        let rem = inner_w.saturating_sub(display_width(&padded));
        lines.push(Line::from(vec![
            Span::styled(padded, theme.key_hint()),
            Span::raw(truncate_width(desc, rem)),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        truncate_width(" Press Esc or ? to close.", inner_w),
        theme.muted(),
    ));

    frame.render_widget(Clear, rect);
    let block = Block::default()
        .title(" Keys ")
        .borders(Borders::ALL)
        .border_style(theme.border());
    frame.render_widget(Paragraph::new(lines).block(block), rect);
}

fn build_overview(
    data: &LiveData,
    now: UtcInstant,
    width: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();

    if data.subscriptions.subscriptions.is_empty() {
        lines.push(Line::styled("No connected subscriptions.", theme.heading()));
        for wrapped in wrap_line(
            "Run `mms connect` in another terminal to connect a provider.",
            width,
        ) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    } else {
        for (idx, sub) in data.subscriptions.subscriptions.iter().enumerate() {
            if idx > 0 {
                lines.push(Line::raw(""));
            }
            push_subscription(&mut lines, sub, now, data.zone.as_deref(), width, theme);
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
            "Open reminders (press d to dismiss oldest)",
            theme.notice(),
        ));
        for notice in &data.notices {
            let when = sanitize(&format_moment(&notice.at, None));
            let text = sanitize(&notice.text);
            let line = format!("  {when}  {text} {}", notice.instead);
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
            Span::styled("  · waiting for reading", theme.muted()),
        ]));
        if let Some(problem) = sub.problem {
            push_problem(lines, sub.provider, problem, width, theme);
        }
        return;
    };

    // Build header line: Provider · Plan · Account    age · source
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
        let msg = "  [UNVERIFIED] Subscription identity is held until confirmed.";
        for wrapped in wrap_line(msg, width) {
            lines.push(Line::styled(wrapped, theme.warn()));
        }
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
        let note = if pool.identity == Identity::Unresolved {
            " (identity unverified)"
        } else {
            ""
        };
        lines.push(Line::styled(
            format!("  Pool {}{note}:", index + 1),
            theme.muted(),
        ));
    } else if pool.identity == Identity::Unresolved && !held_shown {
        lines.push(Line::styled("  Identity: unverified", theme.muted()));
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

    let stale = !matches!(meter.freshness, Freshness::Fresh);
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
            if pct >= 100.0 {
                row1.push(Span::styled(" [EXHAUSTED]", theme.alert()));
            } else if pct >= 85.0 {
                row1.push(Span::styled(" [HIGH]", theme.warn()));
            }
        }
        other => {
            let text = sanitize(&meter_usage(other));
            let avail = width.saturating_sub(indent.len() + label_col + 1);
            row1.push(Span::styled(truncate_width(&text, avail), theme.muted()));
        }
    }

    if let Some(fresh_tag) = short_freshness_tag(&meter.freshness) {
        row1.push(Span::styled(format!(" [{fresh_tag}]"), theme.warn()));
    }
    lines.push(Line::from(row1));

    // Line 2: reset time, moving countdown, and detailed freshness note if stale.
    let reset_text = format_live_reset(&meter.reset_at, now, zone);
    let detail = match meter_freshness(&meter.freshness) {
        Some(note) => format!("{reset_text} · {}", sanitize(&note)),
        None => reset_text,
    };
    let sub_indent = format!("{indent}{}", " ".repeat(label_col + 1));
    let full_detail = format!("{sub_indent}{detail}");
    let style = if matches!(meter.reset_at, Field::Known(at) if at.value() <= now.value()) || stale
    {
        theme.warn()
    } else {
        theme.muted()
    };
    for wrapped in wrap_line(&full_detail, width) {
        lines.push(Line::styled(wrapped, style));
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

fn format_live_reset(reset_at: &Field<UtcInstant>, now: UtcInstant, zone: Option<&str>) -> String {
    let Field::Known(at) = *reset_at else {
        let Field::Missing(reason) = *reset_at else {
            unreachable!()
        };
        return format!("reset missing ({})", missing_reason(reason));
    };
    let clock = sanitize(&format_clock(at, zone));
    let left_secs = (at.value() - now.value()).whole_seconds();
    if left_secs > 0 {
        format!("resets {clock} (in {})", format_countdown(left_secs as u64))
    } else {
        format!("reset due {clock}")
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
            let when = sanitize(&format_moment(&next.request, None));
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
            let has_saved = data
                .schedule_view
                .subscriptions
                .iter()
                .any(|sub| sub.saved.is_some());
            let text = if has_saved {
                "  None in the next workdays."
            } else {
                "  No schedules configured. Run `mms schedule` to view or edit."
            };
            for wrapped in wrap_line(text, width) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
        }
    }

    if let Some((sub, when)) = earliest_rem {
        let name = sanitize(&subscription_name(sub));
        let moment = sanitize(&format_moment(when, None));
        let line = format!("  Next reminder ({name}): {moment}");
        for wrapped in wrap_line(&line, width) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    }
}

fn build_schedule(data: &LiveData, width: usize, theme: Theme) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    for wrapped in wrap_line(
        "Automatic sending stays locked by permission checks in this version.",
        width,
    ) {
        lines.push(Line::styled(wrapped, theme.warn()));
    }
    lines.push(Line::raw(""));

    if !data.schedule_view.readable {
        for wrapped in wrap_line(
            "The saved schedules can't be read. Nothing is sent as long as they can't be read.",
            width,
        ) {
            lines.push(Line::styled(wrapped, theme.alert()));
        }
        return lines;
    }

    let formatted =
        schedule_format::format_view(&data.schedule_view, data.pause.is_paused(), false);
    push_plain_block(&mut lines, &formatted, width, Style::default());
    lines
}

fn build_activity(data: &LiveData, width: usize, theme: Theme) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let Some(rows) = &data.activity else {
        for wrapped in wrap_line("Activity couldn't be read. Check local storage.", width) {
            lines.push(Line::styled(wrapped, theme.alert()));
        }
        return lines;
    };

    let formatted = activity::format_rows(
        rows,
        false,
        "Run `mms activity --limit N` to see older entries.",
    );
    push_plain_block(&mut lines, &formatted, width, Style::default());
    lines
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

#[cfg(test)]
mod tests {
    use super::*;
    use mms_dispatch::{Suggestions, View};
    use mms_domain::{ProviderId, Snapshot, UtcInstant, Version};
    use mms_refresh::{Subscription as RefreshSub, Subscriptions};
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
            notices: vec![],
            pause: PauseState::Paused,
            zone: Some("UTC".to_owned()),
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
}
