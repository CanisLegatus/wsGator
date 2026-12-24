//! Terminal inspector for saved wsGator schema-v1 reports.

use crossterm::{
    cursor::Show,
    event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use futures::StreamExt;
use ratatui::{
    DefaultTerminal, Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Cell, Paragraph, Row, Table},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File},
    io::{self, IsTerminal, Read},
    path::Path,
    task::Poll,
};

const MAX_REPORT_BYTES: u64 = 8 * 1024 * 1024;

// Match the control deck palette while keeping this module independent of tui internals.
const BG: Color = Color::Rgb(8, 13, 22);
const PANEL: Color = Color::Rgb(13, 22, 34);
const EDGE: Color = Color::Rgb(47, 67, 86);
const TEXT: Color = Color::Rgb(213, 229, 240);
const MUTED: Color = Color::Rgb(111, 136, 157);
const CYAN: Color = Color::Rgb(73, 218, 230);
const GREEN: Color = Color::Rgb(160, 235, 105);
const AMBER: Color = Color::Rgb(255, 184, 108);
const RED: Color = Color::Rgb(255, 113, 143);

/// Inspect local JSON files inside an interactive terminal. The first path is the
/// current report. Pass a baseline to compare the two saved runs.
pub async fn run(report: &Path, baseline: Option<&Path>) -> Result<(), String> {
    let mut inspector = Inspector::load(report, baseline)?;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("The offline inspector needs an interactive terminal.".into());
    }

    let interrupt = tokio::signal::ctrl_c();
    tokio::pin!(interrupt);
    // Register before changing the terminal so an early SIGINT can restore it.
    if let Poll::Ready(result) = futures::poll!(&mut interrupt) {
        return result.map_err(|err| terminal_error("listen for Ctrl+C", err));
    }
    let mut terminal = Screen::enter().map_err(|err| terminal_error("initialize", err))?;
    let mut input = EventStream::new();

    loop {
        terminal
            .0
            .draw(|frame| inspector.draw(frame))
            .map_err(|err| terminal_error("draw", err))?;
        let event = tokio::select! {
            result = &mut interrupt => {
                return result.map_err(|err| terminal_error("listen for Ctrl+C", err));
            }
            event = input.next() => event,
        };
        match event {
            Some(Ok(Event::Key(key))) if inspector.key(key) => return Ok(()),
            Some(Ok(_)) => {}
            Some(Err(err)) => return Err(terminal_error("read input", err)),
            None => return Ok(()),
        }
    }
}

fn terminal_error(action: &str, err: io::Error) -> String {
    format!("Offline terminal: {action} failed ({:?}).", err.kind())
}

struct Screen(DefaultTerminal);

impl Screen {
    fn enter() -> io::Result<Self> {
        let mut screen = Self(Terminal::new(CrosstermBackend::new(io::stdout()))?);
        enable_raw_mode()?;
        execute!(screen.0.backend_mut(), EnterAlternateScreen)?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(self.0.backend_mut(), LeaveAlternateScreen);
        let _ = execute!(self.0.backend_mut(), Show);
        let _ = disable_raw_mode();
    }
}

fn colors_enabled(no_color: Option<&OsStr>) -> bool {
    no_color.is_none_or(OsStr::is_empty)
}

// Deserialize only the measurements shown here. Free-form report strings such as
// target, subprotocol, version and load profile never reach the renderer.
#[derive(Deserialize)]
struct Report {
    requested_connections: u64,
    interrupted: bool,
    attempted: u64,
    connected: u64,
    peak_active: u64,
    completed: u64,
    active_at_end: u64,
    cancelled_connects: u64,
    not_attempted: u64,
    load_duration_seconds: f64,
    elapsed_seconds: f64,
    handshake: Option<Latency>,
    ping_rtt: Option<Latency>,
    #[serde(deserialize_with = "read_errors")]
    errors: Errors,
}

#[derive(Deserialize)]
struct Latency {
    samples: u64,
    p95_ms: f64,
}

#[derive(Deserialize)]
struct Schema {
    schema_version: u32,
}

fn read_report(path: &Path, name: &str) -> Result<Report, String> {
    let io_error = |err: io::Error| format!("{name}: cannot read file ({:?}).", err.kind());
    let too_big = || format!("{name}: file exceeds the 8 MiB limit.");
    let metadata = fs::metadata(path).map_err(io_error)?;
    if !metadata.is_file() {
        return Err(format!("{name}: expected a regular file."));
    }
    if metadata.len() > MAX_REPORT_BYTES {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(io_error)?
        .take(MAX_REPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_REPORT_BYTES {
        return Err(too_big());
    }
    decode(&bytes, name)
}

fn decode(bytes: &[u8], name: &str) -> Result<Report, String> {
    // Serde errors can quote arbitrary input. Keep only the safe position.
    let invalid = |err: serde_json::Error| {
        format!(
            "{name}: invalid report JSON (line {}, column {}).",
            err.line(),
            err.column()
        )
    };
    let schema: Schema = serde_json::from_slice(bytes).map_err(invalid)?;
    if schema.schema_version != 1 {
        return Err(format!(
            "{name}: unsupported schema v{} (expected v1).",
            schema.schema_version
        ));
    }
    let report: Report = serde_json::from_slice(bytes).map_err(invalid)?;
    if [
        Some(report.load_duration_seconds),
        Some(report.elapsed_seconds),
        report.handshake.as_ref().map(|latency| latency.p95_ms),
        report.ping_rtt.as_ref().map(|latency| latency.p95_ms),
    ]
    .into_iter()
    .flatten()
    .any(|value| value < 0.0)
    {
        return Err(format!(
            "{name}: durations and latency must be nonnegative."
        ));
    }
    Ok(report)
}

#[derive(Clone, Copy)]
enum ErrorGroup {
    Incomplete,
    ConnectTimeout,
    Connect,
    PongTimeout,
    RemoteEnd,
    Read,
    Write,
    Close,
    ClientTask,
    Other,
}

use ErrorGroup::*;

const ERROR_GROUPS: [(ErrorGroup, &str, &str); 10] = [
    (Incomplete, "Incomplete load", "Incomplete"),
    (ConnectTimeout, "Connect timeout", "Conn. t/o"),
    (Connect, "Connect failure", "Connect"),
    (PongTimeout, "Pong timeout", "Pong t/o"),
    (RemoteEnd, "Remote close / EOF", "Remote end"),
    (Read, "Read failure", "Read"),
    (Write, "Write failure", "Write"),
    (Close, "Close failure", "Close"),
    (ClientTask, "Client task failed", "Task fail"),
    (Other, "Other errors", "Other"),
];

type Errors = [u128; ERROR_GROUPS.len()];

fn read_errors<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Errors, D::Error> {
    let mut errors = [0; ERROR_GROUPS.len()];
    for (category, count) in BTreeMap::<String, u64>::deserialize(deserializer)? {
        // Never print a key from the file. Unknown categories still count.
        let group = match category.as_str() {
            "load_incomplete" => Incomplete,
            "connect_timeout" => ConnectTimeout,
            "pong_timeout" => PongTimeout,
            "remote_closed" | "remote_eof" => RemoteEnd,
            "client_task_failed" => ClientTask,
            key if key.starts_with("connect_") => Connect,
            key if key.starts_with("read_") => Read,
            key if key.starts_with("write_") => Write,
            key if key.starts_with("close_") => Close,
            _ => Other,
        };
        errors[group as usize] += u128::from(count);
    }
    Ok(errors)
}

impl Report {
    fn error_count(&self) -> u128 {
        self.errors.iter().sum()
    }

    fn status(&self) -> (&'static str, Color) {
        if self.interrupted {
            ("STOPPED", AMBER)
        } else if self.error_count() > 0 {
            ("ERRORS", RED)
        } else if self.connected < self.requested_connections {
            ("PARTIAL", AMBER)
        } else {
            ("OK", GREEN)
        }
    }

    fn connected_percent(&self) -> Option<f64> {
        (self.requested_connections > 0)
            .then(|| self.connected as f64 * 100.0 / self.requested_connections as f64)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Overview,
    Errors,
}

pub(crate) struct Inspector {
    current: Report,
    baseline: Option<Report>,
    page: Page,
    offset: usize,
    last_offset: usize,
    color: bool,
}

impl Inspector {
    pub(crate) fn load(report: &Path, baseline: Option<&Path>) -> Result<Self, String> {
        let report = read_report(report, "Report")?;
        let baseline = baseline
            .map(|path| read_report(path, "Baseline"))
            .transpose()?;
        Ok(Self::new(
            report,
            baseline,
            colors_enabled(std::env::var_os("NO_COLOR").as_deref()),
        ))
    }

    #[cfg(not(feature = "diagnostic-container"))]
    pub(crate) fn from_session(bytes: &[u8], baseline: Option<&Path>) -> Result<Self, String> {
        Ok(Self::new(
            decode(bytes, "Session")?,
            baseline.map(|p| read_report(p, "Baseline")).transpose()?,
            colors_enabled(std::env::var_os("NO_COLOR").as_deref()),
        ))
    }

    fn new(current: Report, baseline: Option<Report>, color: bool) -> Self {
        Self {
            current,
            baseline,
            page: Page::Overview,
            offset: 0,
            last_offset: 0,
            color,
        }
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return key.code == KeyCode::Char('c');
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return true,
            KeyCode::Char('1') | KeyCode::Left => self.select(Page::Overview),
            KeyCode::Char('2') | KeyCode::Right => self.select(Page::Errors),
            KeyCode::Tab | KeyCode::BackTab => self.select(match self.page {
                Page::Overview => Page::Errors,
                Page::Errors => Page::Overview,
            }),
            KeyCode::Up | KeyCode::Char('k') => self.offset = self.offset.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.offset = (self.offset + 1).min(self.last_offset)
            }
            KeyCode::Home => self.offset = 0,
            KeyCode::End => self.offset = self.last_offset,
            _ => {}
        }
        false
    }

    fn select(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.offset = 0;
        }
    }

    fn style(&self, color: Color) -> Style {
        if self.color {
            Style::default().fg(color)
        } else {
            Style::default()
        }
    }

    fn background(&self, style: Style, color: Color) -> Style {
        if self.color { style.bg(color) } else { style }
    }

    pub(crate) fn draw(&mut self, frame: &mut Frame) {
        self.draw_in(frame, frame.area());
    }
    pub(crate) fn draw_in(&mut self, frame: &mut Frame, area: Rect) {
        frame.render_widget(
            Block::new().style(self.background(self.style(TEXT), BG)),
            area,
        );
        let [title, tabs, content, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);
        let title_text = if area.width >= 29 {
            "▰ wsGator / OFFLINE INSPECTOR"
        } else {
            "wsGator / OFFLINE"
        };
        frame.render_widget(
            Paragraph::new(title_text).style(self.style(CYAN).add_modifier(Modifier::BOLD)),
            title,
        );
        let embedded = area != frame.area();
        let tab = |page, label| {
            let style = if self.page != page {
                self.style(MUTED)
            } else if self.color {
                self.style(BG).bg(CYAN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().add_modifier(Modifier::REVERSED)
            };
            Span::styled(label, style)
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                tab(
                    Page::Overview,
                    if embedded {
                        " ← Overview "
                    } else {
                        " 1 Overview "
                    },
                ),
                Span::raw(" "),
                tab(
                    Page::Errors,
                    if embedded {
                        " → Errors "
                    } else {
                        " 2 Errors "
                    },
                ),
            ])),
            tabs,
        );
        let panel = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(self.style(EDGE))
            .style(self.background(self.style(TEXT), PANEL));
        let body = if area.width >= 64 && area.height >= 12 {
            let inner = panel.inner(content);
            frame.render_widget(panel, content);
            inner
        } else {
            content
        };
        self.draw_metrics(frame, body);

        let hints = if embedded {
            "Esc Back  ·  Tab switch  ·  ↑↓ scroll"
        } else if area.width >= 60 {
            "q/Esc quit  ·  Tab switch  ·  ↑↓ scroll  ·  Home/End"
        } else {
            "q quit  Tab view  ↑↓ scroll"
        };
        let remaining = self.last_offset > self.offset;
        let scroll = match (self.offset > 0, remaining) {
            (true, true) => " ↑↓",
            (true, false) => " ↑",
            (false, true) => " ↓",
            (false, false) => "",
        };
        frame.render_widget(
            Paragraph::new(format!("{hints}{scroll}")).style(self.style(MUTED)),
            footer,
        );
    }

    fn draw_metrics(&mut self, frame: &mut Frame, body: Rect) {
        let comparing = self.baseline.is_some();
        let show_delta = comparing && body.width >= 48;
        let label_width = (body.width / 3).clamp(1, 23);
        let value_columns = if show_delta {
            3
        } else if comparing {
            2
        } else {
            1
        };
        let value_width = body.width.saturating_sub(label_width + value_columns) / value_columns;
        let mut widths = vec![Constraint::Length(label_width)];
        widths.resize(
            1 + usize::from(value_columns),
            Constraint::Length(value_width),
        );
        let mut headers = vec![
            if self.page == Page::Overview {
                "Metric"
            } else if label_width >= 11 {
                "Error group"
            } else {
                "Group"
            },
            "Run",
        ];
        if comparing {
            headers.push("Base");
        }
        if show_delta {
            headers.push("Raw Δ");
        }
        let metrics = self.metrics(label_width);
        let visible = body.height.saturating_sub(1) as usize;
        self.last_offset = metrics.len().saturating_sub(visible.max(1));
        self.offset = self.offset.min(self.last_offset);
        let width = usize::from(value_width);
        let rows = metrics
            .into_iter()
            .skip(self.offset)
            .take(visible)
            .map(|(label, metric)| {
                let (current, base, delta) = self.values(metric, width);
                let mut cells = vec![Cell::from(label), current];
                if comparing {
                    cells.push(base);
                }
                if show_delta {
                    cells.push(Cell::from(delta));
                }
                Row::new(cells)
            });
        frame.render_widget(
            Table::new(rows, widths)
                .column_spacing(1)
                .header(Row::new(headers).style(self.style(CYAN).add_modifier(Modifier::BOLD))),
            body,
        );
    }

    fn metrics(&self, label_width: u16) -> Vec<(&'static str, Metric)> {
        let wide = label_width >= 18;
        if self.page == Page::Errors {
            let mut metrics = vec![("Errors", Metric::Count(Report::error_count))];
            for (group, label, short) in ERROR_GROUPS {
                let value = |report: &Report| report.errors[group as usize];
                if value(&self.current) > 0 || self.baseline.as_ref().is_some_and(|r| value(r) > 0)
                {
                    metrics.push((if wide { label } else { short }, Metric::ErrorGroup(group)));
                }
            }
            return metrics;
        }
        vec![
            ("Status", Metric::Status),
            ("Connected", Metric::Connected),
            ("Errors", Metric::Count(Report::error_count)),
            (
                if wide {
                    "Handshake p95 (ms)"
                } else {
                    "HS p95 ms"
                },
                Metric::Decimal(|r| p95(&r.handshake)),
            ),
            (
                if wide {
                    "Ping RTT p95 (ms)"
                } else {
                    "RTT p95 ms"
                },
                Metric::Decimal(|r| p95(&r.ping_rtt)),
            ),
            ("Attempted", Metric::Count(|r| r.attempted.into())),
            (
                if wide { "Peak active" } else { "Peak" },
                Metric::Count(|r| r.peak_active.into()),
            ),
            ("Completed", Metric::Count(|r| r.completed.into())),
            ("Active end", Metric::Count(|r| r.active_at_end.into())),
            ("Cancelled", Metric::Count(|r| r.cancelled_connects.into())),
            ("Not tried", Metric::Count(|r| r.not_attempted.into())),
            ("HS samples", Metric::Count(|r| samples(&r.handshake))),
            ("RTT samples", Metric::Count(|r| samples(&r.ping_rtt))),
            (
                "Load (s)",
                Metric::Decimal(|r| Some(r.load_duration_seconds)),
            ),
            ("Total (s)", Metric::Decimal(|r| Some(r.elapsed_seconds))),
        ]
    }

    fn values(&self, metric: Metric, width: usize) -> (Cell<'static>, Cell<'static>, String) {
        let value = |report: &Report| -> Cell<'static> {
            match metric {
                Metric::Status => {
                    let (label, color) = report.status();
                    Cell::from(label).style(self.style(color).add_modifier(Modifier::BOLD))
                }
                Metric::Connected => {
                    let part_width = width.saturating_sub(1) / 2;
                    let ratio = format!("{}/{}", report.connected, report.requested_connections);
                    if ratio.len() <= width {
                        Cell::from(ratio)
                    } else {
                        Cell::from(format!(
                            "{}/{}",
                            count(report.connected.into(), part_width),
                            count(report.requested_connections.into(), part_width),
                        ))
                    }
                }
                Metric::Count(count_value) => Cell::from(count(count_value(report), width)),
                Metric::ErrorGroup(group) => {
                    Cell::from(count(report.errors[group as usize], width))
                }
                Metric::Decimal(value) => {
                    Cell::from(optional(value(report).map(|n| decimal(n, width))))
                }
            }
        };
        let current = value(&self.current);
        let Some(base) = self.baseline.as_ref() else {
            return (current, Cell::default(), String::new());
        };
        let delta = match metric {
            Metric::Status => String::new(),
            Metric::Connected => optional(
                self.current
                    .connected_percent()
                    .zip(base.connected_percent())
                    .map(|(current, base)| format!("{:+.1} pp", current - base)),
            ),
            Metric::Decimal(value) => optional(
                value(&self.current)
                    .zip(value(base))
                    .map(|(current, base)| signed_decimal(current - base, width)),
            ),
            Metric::Count(value) => signed_count(value(&self.current), value(base), width),
            Metric::ErrorGroup(group) => signed_count(
                self.current.errors[group as usize],
                base.errors[group as usize],
                width,
            ),
        };
        (current, value(base), delta)
    }
}

#[derive(Clone, Copy)]
enum Metric {
    Status,
    Connected,
    Count(fn(&Report) -> u128),
    ErrorGroup(ErrorGroup),
    Decimal(fn(&Report) -> Option<f64>),
}

fn samples(latency: &Option<Latency>) -> u128 {
    latency.as_ref().map_or(0, |latency| latency.samples.into())
}

fn p95(latency: &Option<Latency>) -> Option<f64> {
    latency
        .as_ref()
        .filter(|latency| latency.samples > 0)
        .map(|latency| latency.p95_ms)
}

fn optional(value: Option<String>) -> String {
    value.unwrap_or_else(|| "—".into())
}

fn count(value: u128, width: usize) -> String {
    let text = value.to_string();
    if text.len() <= width {
        text
    } else {
        let precision = width.saturating_sub(5).min(2);
        format!("{:.precision$e}", value as f64)
    }
}

fn signed_count(current: u128, baseline: u128, width: usize) -> String {
    if current == baseline {
        return "0".into();
    }
    let sign = if current > baseline { '+' } else { '-' };
    format!(
        "{sign}{}",
        count(current.abs_diff(baseline), width.saturating_sub(1))
    )
}

fn decimal(value: f64, width: usize) -> String {
    let fixed = format!("{value:.3}");
    if fixed.len() <= width && (value == 0.0 || value.abs() >= 0.0005) {
        fixed
    } else {
        format!("{value:.1e}")
    }
}

fn signed_decimal(value: f64, width: usize) -> String {
    if value == 0.0 {
        "0.000".into()
    } else {
        let sign = if value > 0.0 { '+' } else { '-' };
        format!("{sign}{}", decimal(value.abs(), width.saturating_sub(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, buffer::Buffer};
    use serde_json::{Value, json};

    fn fixture(connected: u64, errors: Value, handshake: Option<f64>) -> Value {
        json!({
            "schema_version": 1,
            "target": "wss://private.test/path-secret?token=query-secret",
            "version": "version-secret",
            "behavior": "behavior-secret",
            "subprotocol": "protocol-secret",
            "load_profile": "profile-secret",
            "headers": {"Authorization": "header-secret"},
            "phases": [{"kind": "phase-secret"}],
            "requested_connections": 10,
            "interrupted": false,
            "attempted": 10,
            "connected": connected,
            "peak_active": connected,
            "completed": connected,
            "active_at_end": 0,
            "cancelled_connects": 0,
            "not_attempted": 0,
            "load_duration_seconds": 4.0,
            "elapsed_seconds": 4.2,
            "handshake": handshake.map(|p95_ms| json!({"samples": connected, "p95_ms": p95_ms})),
            "ping_rtt": {"samples": 0, "p95_ms": 99.0},
            "errors": errors,
        })
    }

    fn report(fixture: &Value) -> Report {
        decode(fixture.to_string().as_bytes(), "Report").unwrap()
    }

    fn render(inspector: &mut Inspector, width: u16, height: u16) -> (String, Buffer) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| inspector.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let text = (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        (text, buffer.clone())
    }

    #[test]
    fn overview_compares_health_coverage_errors_and_p95_in_small_terminals() {
        let current = report(&fixture(8, json!({"connect_timeout": 2}), Some(5.25)));
        let baseline = report(&fixture(10, json!({}), Some(3.25)));
        let mut view = Inspector::new(current, Some(baseline), true);
        for (width, height) in [(32, 9), (40, 12), (48, 12), (64, 12), (100, 30)] {
            let (text, buffer) = render(&mut view, width, height);
            for cells in [
                &["Status", "ERRORS", "OK"][..],
                &["Connected", "8/10", "10/10"],
                &["Errors", "2", "0"],
                &["p95", "5.250", "3.250"],
                &["RTT", "—", "—"],
            ] {
                assert!(
                    text.lines().any(|line| {
                        let mut remaining = line;
                        cells.iter().all(|cell| {
                            remaining.split_once(cell).is_some_and(|(_, suffix)| {
                                remaining = suffix;
                                true
                            })
                        })
                    }),
                    "missing {cells:?} at {width}x{height}:\n{text}"
                );
            }
            assert!(text.contains("Base"), "{text}");
            assert!(buffer.content().iter().any(|cell| cell.fg == RED));
            assert!(buffer.content().iter().any(|cell| cell.fg == GREEN));
            assert_eq!(text.contains("Raw Δ"), width >= 48, "{text}");
            if width >= 48 {
                assert!(text.contains("-20.0 pp"), "{text}");
                assert!(text.contains("+2.000"), "{text}");
            }
        }
    }

    #[test]
    fn no_color_retains_status_and_never_displays_report_strings() {
        let mut current = fixture(
            8,
            json!({"wss://private.test/error-secret": 3, "read_token-secret": 4}),
            None,
        );
        current["interrupted"] = json!(true);
        let baseline = fixture(8, json!({"connect_timeout": 1}), Some(2.75));
        assert!(colors_enabled(None));
        assert!(colors_enabled(Some(OsStr::new(""))));
        for setting in ["1", "0"] {
            let color = colors_enabled(Some(OsStr::new(setting)));
            let mut view = Inspector::new(report(&current), Some(report(&baseline)), color);
            for (width, height) in [(32, 9), (80, 20), (120, 32)] {
                let (text, buffer) = render(&mut view, width, height);
                assert!(
                    text.contains("STOPPED") && text.contains("ERRORS"),
                    "{text}"
                );
                assert!(text.contains("2.750") && text.contains('—'), "{text}");
                assert!(
                    buffer
                        .content()
                        .iter()
                        .all(|cell| cell.bg == Color::Reset && cell.fg == Color::Reset)
                );
                assert!(
                    !text.contains("secret") && !text.contains("wss://"),
                    "{text}"
                );
            }
            view.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
            let (text, _) = render(&mut view, 80, 16);
            assert!(
                text.contains("Read failure") && text.contains("Other errors"),
                "{text}"
            );
            assert!(
                text.contains("Connect timeout") && text.contains("-1"),
                "{text}"
            );
            assert!(
                !text.contains("secret") && !text.contains("wss://"),
                "{text}"
            );
        }
    }

    #[test]
    fn single_run_scrolls_switches_pages_and_recovers_after_resize() {
        let current = report(&fixture(8, json!({}), None));
        let mut view = Inspector::new(current, None, true);
        let (text, _) = render(&mut view, 32, 9);
        assert!(text.contains("PARTIAL") && !text.contains("Base"), "{text}");
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert!(!view.key(key(KeyCode::Down)));
        assert!(view.offset > 0);
        view.key(key(KeyCode::End));
        assert!(render(&mut view, 32, 9).0.contains("Total (s)"));
        render(&mut view, 1, 1);
        render(&mut view, 100, 30);
        assert_eq!(view.offset, 0);
        view.key(key(KeyCode::Char('2')));
        let (text, _) = render(&mut view, 32, 9);
        assert!(text.contains("Group") && text.contains("0"), "{text}");
        view.key(key(KeyCode::Left));
        assert!(view.page == Page::Overview);
        assert!(view.key(key(KeyCode::Esc)));
        assert!(!view.key(KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        )));
        assert!(view.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    #[test]
    fn report_errors_hide_untrusted_values_and_reject_incompatible_schema() {
        let mut value = fixture(10, json!({}), None);
        value["schema_version"] = json!(2);
        assert_eq!(
            decode(value.to_string().as_bytes(), "Baseline")
                .err()
                .unwrap(),
            "Baseline: unsupported schema v2 (expected v1)."
        );
        value["schema_version"] = json!(1);
        value["connected"] = json!("wss://private.test/parse-secret");
        let error = decode(value.to_string().as_bytes(), "Report")
            .err()
            .unwrap();
        assert!(error.starts_with("Report: invalid report JSON"));
        assert!(!error.contains("secret") && !error.contains("wss://"));
        let error = read_report(Path::new("private-file-name-token"), "Report")
            .err()
            .unwrap();
        assert!(error.starts_with("Report: cannot read file"));
        assert!(!error.contains("private-file-name-token"));
    }

    #[test]
    fn large_error_totals_and_deltas_do_not_overflow() {
        let current = report(&fixture(
            10,
            json!({"write_timeout": u64::MAX, "other-category": u64::MAX}),
            None,
        ));
        let baseline = report(&fixture(10, json!({}), None));
        assert_eq!(current.error_count(), u128::from(u64::MAX) * 2);
        let mut view = Inspector::new(current, Some(baseline), true);
        render(&mut view, 32, 9);
        render(&mut view, 80, 20);
    }
}
