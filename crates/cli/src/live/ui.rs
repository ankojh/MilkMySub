//! Pure ratatui frame layout, chrome (header, tabs, reminder strip, footer,
//! help), and state container for the live `mms` terminal app.
//!
//! Draws exclusively from an owned [`LiveData`] snapshot — never acquires the
//! ledger lock or calls `Schedules::view`, `suggestions`, or `activity`.
use crate::{
    engine::{LiveData, PauseState},
    format::{format_clock, provider_name},
    live::{
        activity::ActivityState,
        overview,
        queue::QueueState,
        schedule::ScheduleState,
        settings::SettingsState,
        text::{Theme, display_width, sanitize, truncate_width, wrap_line},
        widgets::adjust_scroll,
    },
};
use mms_domain::UtcInstant;
use mms_storage::Remind;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
};

const MIN_WIDTH: u16 = 40;
const MIN_HEIGHT: u16 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Schedule,
    Activity,
    Settings,
    Queue,
}

impl Tab {
    pub const ALL: [Self; 5] = [
        Self::Overview,
        Self::Schedule,
        Self::Activity,
        Self::Settings,
        Self::Queue,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Schedule => 1,
            Self::Activity => 2,
            Self::Settings => 3,
            Self::Queue => 4,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Schedule => "Schedule",
            Self::Activity => "Activity",
            Self::Settings => "Settings",
            Self::Queue => "Queue",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

pub struct UiState {
    pub tab: Tab,
    scroll: [u16; Tab::ALL.len()],
    pub show_help: bool,
    pub note: Option<String>,
    pub notice: Option<u64>,
    pub page_height: u16,
    max_scroll: u16,
    pub queue: QueueState,
    pub schedule: ScheduleState,
    pub activity: ActivityState,
    pub settings: SettingsState,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            tab: Tab::Overview,
            scroll: [0; Tab::ALL.len()],
            show_help: false,
            note: None,
            notice: None,
            page_height: 18,
            max_scroll: 0,
            queue: QueueState::default(),
            schedule: ScheduleState::default(),
            activity: ActivityState::default(),
            settings: SettingsState::default(),
        }
    }
}

impl UiState {
    pub fn notice_index(&self, data: &LiveData) -> usize {
        data.notices
            .iter()
            .position(|n| Some(n.number) == self.notice)
            .unwrap_or(0)
    }

    pub fn blocks_global_shortcuts(&self) -> bool {
        self.show_help
            || (self.tab == Tab::Queue && self.queue.busy())
            || (self.tab == Tab::Schedule && self.schedule.is_editing())
            || (self.tab == Tab::Activity && self.activity.editing_filter)
            || (self.tab == Tab::Settings && self.settings.has_popup())
    }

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

/// Returns true when the visible screen has a live `<24h` countdown ticking every second.
pub fn has_live_seconds(data: &LiveData, tab: Tab, now: UtcInstant) -> bool {
    tab == Tab::Overview && overview::has_live_seconds(data, now)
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
        ui.queue.reset_review();
        draw_too_small(frame, area, theme);
        return;
    }

    let has_notices = !data.notices.is_empty();
    let mut constraints = vec![
        Constraint::Length(1), // header
        Constraint::Length(1), // tabs / setup bar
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
    if let Some(note) = &ui.note {
        frame.render_widget(
            Paragraph::new(Line::styled(sanitize(note), theme.warn())),
            divider_area,
        );
    } else {
        draw_divider(frame, divider_area, theme);
    }
    if let Some(area) = notice_area {
        draw_notice_strip(frame, area, data, ui.notice_index(data), theme);
    }

    if ui.tab == Tab::Schedule
        && let Some(editor) = &mut ui.schedule.editor
    {
        let (scroll, total, shown) = editor.draw(frame, content_area, theme);
        draw_tabs(frame, tabs_area, ui, scroll, total, shown, theme);
        draw_footer(frame, footer_area, data, ui, theme);
        ui.schedule.draw_popups(frame, area, theme);
        return;
    }
    if ui.tab == Tab::Queue && ui.queue.draw_review(frame, content_area, data, theme) {
        draw_tabs(frame, tabs_area, ui, 0, 0, 0, theme);
        draw_footer(frame, footer_area, data, ui, theme);
        return;
    }
    let width = usize::from(content_area.width);
    let (lines, focus_range) = match ui.tab {
        Tab::Overview => (overview::build_overview(data, now, width, theme), None),
        Tab::Queue => ui.queue.build_lines(data, width, theme),
        Tab::Schedule => ui.schedule.build_lines(data, width, theme),
        Tab::Activity => ui.activity.build_lines(data, width, theme),
        Tab::Settings => {
            let (lines, range) = ui.settings.build_lines(data, width, theme);
            (lines, Some(range))
        }
    };

    let visible_rows = usize::from(content_area.height);
    let total_rows = lines.len();
    let max_scroll = total_rows
        .saturating_sub(visible_rows)
        .min(u16::MAX as usize) as u16;
    ui.max_scroll = max_scroll;
    ui.page_height = content_area.height.max(1);

    let mut scroll = ui.scroll_offset().min(max_scroll);
    if let Some((f_start, f_end)) = focus_range {
        adjust_scroll(&mut scroll, f_start, f_end, visible_rows, total_rows);
    }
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

    draw_footer(frame, footer_area, data, ui, theme);

    match ui.tab {
        Tab::Queue => ui.queue.draw_popups(frame, area, theme),
        Tab::Schedule => ui.schedule.draw_popups(frame, area, theme),
        Tab::Activity => {
            if let Some(dialog) = &mut ui.activity.discard {
                dialog.draw(frame, area, theme);
            }
        }
        Tab::Settings => ui.settings.draw_popups(frame, area, theme),
        _ => {}
    }

    if ui.show_help {
        draw_help_popup(frame, area, theme);
    }
}

fn draw_too_small(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
    let msg = format!(
        "Terminal too small ({}x{}). Resize to at least {}x{} (80x24 recommended). Ctrl+C quits.",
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

    if ui.settings.first_start {
        let label = "[Setup: Providers]";
        used_width += display_width(label);
        spans.push(Span::styled(label, theme.active_tab()));
    } else {
        for (idx, tab) in Tab::ALL.iter().enumerate() {
            if idx > 0 {
                spans.push(Span::raw(" "));
                used_width += 1;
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
    }

    let right_text = if total_rows > visible_rows {
        let start = usize::from(scroll) + 1;
        let end = (usize::from(scroll) + visible_rows).min(total_rows);
        Some((format!("{start}-{end}/{total_rows}"), theme.muted()))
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

fn draw_notice_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    data: &LiveData,
    index: usize,
    theme: Theme,
) {
    let Some(notice) = data.notices.get(index) else {
        return;
    };
    let count = data.notices.len();
    let prefix = if count > 1 {
        format!("←→ Reminder ({}/{count}): ", index + 1)
    } else {
        "Reminder: ".to_owned()
    };
    let action = match notice.event {
        Remind::Start => "send first message",
        Remind::Reset => "limit resets",
        Remind::SignIn => "sign in again",
        Remind::Blocked => "send manually (blocked)",
    };
    let zone_suffix = match data.zone.as_deref() {
        Some(sys) if !notice.zone.is_empty() && sys != notice.zone => {
            format!(" {}", sanitize(&notice.zone))
        }
        None if !notice.zone.is_empty() => format!(" {}", sanitize(&notice.zone)),
        _ => String::new(),
    };
    let summary = format!(
        "{} · {action} {}{zone_suffix}",
        provider_name(notice.provider),
        sanitize(&notice.at.time),
    );
    let mut spans = Vec::new();
    if display_width(&prefix) + display_width(&summary) <= usize::from(area.width) {
        spans.push(Span::styled(prefix, theme.notice()));
    }
    spans.push(Span::styled(summary, theme.notice()));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, data: &LiveData, ui: &UiState, theme: Theme) {
    let parts: Vec<(&str, &str)> = if ui.show_help {
        vec![("Esc/?", "close help"), ("q", "quit")]
    } else if ui.settings.first_start {
        ui.settings.footer_hints(data)
    } else if ui.blocks_global_shortcuts() {
        match ui.tab {
            Tab::Schedule => ui.schedule.footer_hints(data),
            Tab::Activity => ui.activity.footer_hints(data),
            Tab::Settings => ui.settings.footer_hints(data),
            Tab::Queue => ui.queue.hints(data),
            Tab::Overview => vec![("?", "help"), ("q", "quit")],
        }
    } else {
        let pause_label = if data.pause.is_paused() {
            "resume"
        } else {
            "pause"
        };
        let mut hints: Vec<(&str, &str)> = match ui.tab {
            Tab::Overview => vec![("1-5/Tab", "tabs"), ("r", "refresh"), ("p", pause_label)],
            Tab::Schedule => ui.schedule.footer_hints(data),
            Tab::Activity => ui.activity.footer_hints(data),
            Tab::Settings => ui.settings.footer_hints(data),
            Tab::Queue => ui.queue.hints(data),
        };
        if !data.notices.is_empty() {
            hints.retain(|(key, _)| *key != "O");
            hints.push(("d", "dismiss"));
        }
        hints.push(("?", "help"));
        hints.push(("q", "quit"));
        hints
    };

    let width = usize::from(area.width);
    let mut spans = Vec::new();
    let mut used = 0usize;
    for (idx, (key, desc)) in parts.iter().enumerate() {
        let sep = if idx == 0 { "" } else { "  " };
        let piece_w = sep.len() + display_width(key) + 1 + display_width(desc);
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
    let popup_w = area.width.clamp(38, 72);
    let popup_h = area.height.clamp(12, 22);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);

    let rows: [(&str, &str); 18] = [
        (
            "1 / 2 / 3 / 4 / 5",
            "Overview, Schedule, Activity, Settings, Queue",
        ),
        ("Tab / Shift+Tab", "Next / previous tab (or field in forms)"),
        ("Up/Down, j/k", "Scroll or move selection"),
        ("PgUp / PgDn", "Scroll half a page (and preview in forms)"),
        ("r", "Read all connected providers now"),
        ("p", "Pause or resume scheduling"),
        ("←→ / d", "Overview: select reminder / dismiss shown"),
        (
            "Schedule tab",
            "Enter edit · a enable · s skip/restore · o/O off · m message",
        ),
        ("Activity tab", "f filter · c clear filter · m show more"),
        (
            "Settings tab",
            "c connect/check · x disconnect · u choose CLI",
        ),
        ("Queue tab", "t switch queue · l limits · n new task"),
        ("↑↓ / Enter", "Select task / review text · PgUp/Dn scroll"),
        ("K / J", "Move up / down · e edit · f replace file"),
        ("Space / x / D", "Pause or resume / stop / remove with data"),
        ("a / v / X", "Approve at end / show result / delete result"),
        ("Esc", "Go back (asks before discarding edits)"),
        ("?", "Show or hide this help"),
        ("q / Ctrl+C", "Quit (letters type inside text fields)"),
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
        .title(concat!(
            " Keys · MilkMySub v",
            env!("CARGO_PKG_VERSION"),
            " "
        ))
        .borders(Borders::ALL)
        .border_style(theme.border());
    frame.render_widget(Paragraph::new(lines).block(block), rect);
}

#[cfg(test)]
mod tests;
