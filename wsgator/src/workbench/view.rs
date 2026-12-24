use super::{App, BenchMode, Data, Hit, SHAPES, Tab, tools};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Sparkline, Wrap},
};

const BG: Color = Color::Rgb(7, 16, 25);
const PANEL: Color = Color::Rgb(12, 27, 38);
const EDGE: Color = Color::Rgb(53, 78, 93);
const TEXT: Color = Color::Rgb(224, 240, 244);
const QUIET: Color = Color::Rgb(153, 183, 197);
const AQUA: Color = Color::Rgb(96, 235, 220);
const GOLD: Color = Color::Rgb(255, 202, 110);
const BLUE: Color = Color::Rgb(112, 180, 255);
const PINK: Color = Color::Rgb(249, 156, 239);

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn panel(title: &str) -> Block<'_> {
    Block::default()
        .title(Span::styled(
            title,
            Style::default().fg(AQUA).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .style(Style::default().bg(PANEL).fg(TEXT))
        .border_style(Style::default().fg(EDGE))
}
fn text_color(color: Color) -> Style {
    Style::default().fg(color)
}
fn rect(base: Rect, x: u16, y: u16, w: u16, h: u16) -> Rect {
    Rect::new(
        base.x.saturating_add(x.min(base.width)),
        base.y.saturating_add(y.min(base.height)),
        w.min(base.width.saturating_sub(x)),
        h.min(base.height.saturating_sub(y)),
    )
}
fn ls(a: Rect, c: &[Constraint]) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints(c.to_vec())
        .split(a)
}
fn command(frame: &mut Frame, app: &mut App, label: &str, hit: Hit, area: Rect) {
    if area.is_empty() {
        return;
    }
    frame.render_widget(Paragraph::new(label).style(text_color(AQUA)), area);
    app.hits.push((area, hit));
}
fn tabs(frame: &mut Frame, app: &mut App, area: Rect) {
    let outer = panel(" wsGator   //   workbench ");
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    let list = [
        ("[1] Bench", Tab::Bench),
        ("[2] Tools", Tab::Tools),
        ("[3] Sessions", Tab::Sessions),
    ];
    let mut x = 0u16;
    for (name, t) in list {
        let w = (name.len() as u16) + 2;
        let a = rect(inner, x, 0, w, 1);
        let style = if app.tab == t {
            Style::default()
                .fg(BG)
                .bg(AQUA)
                .add_modifier(Modifier::BOLD)
        } else {
            text_color(TEXT)
        };
        frame.render_widget(Paragraph::new(format!(" {name} ")).style(style), a);
        app.hits.push((a, Hit::Tab(t)));
        x += w;
    }
    if !cfg!(feature = "diagnostic-container") {
        let d = if inner.width >= 53 {
            rect(inner, x + 1, 0, 16, 1)
        } else {
            rect(inner, 0, 1, 16, 1)
        };
        command(frame, app, "[d] Native deck", Hit::Native, d);
    }
    if inner.width >= 68 {
        let label = if cfg!(feature = "diagnostic-container") {
            " DIAGNOSTIC "
        } else {
            " NATIVE + LAB "
        };
        frame.render_widget(
            Paragraph::new(label).style(text_color(QUIET)),
            rect(inner, inner.width - 15, 0, 15, 1),
        );
    }
}
fn footer(frame: &mut Frame, app: &App, area: Rect) {
    let note = Span::styled(clean(&app.notice), text_color(GOLD));
    let keys = match app.tab {
        Tab::Bench => {
            "[Tab] Field  [Enter] Edit  [m] Mode  [s] Start  [x] Stop  [b] Browse  [q] Quit"
        }
        Tab::Tools => {
            "[g] All tools  [m / ← →] Tool  [Tab] Field  [Enter] Edit  [s] Run  [x] Stop  [q] Quit"
        }
        Tab::Sessions => {
            "[↑ ↓] Session  [PgUp PgDn] Scroll result  [r] Replay  [e] Export  [p] Save plan  [q] Quit"
        }
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(note),
            Line::styled(keys, text_color(QUIET)),
        ])
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .borders(Borders::TOP)
                .border_style(text_color(EDGE)),
        ),
        area,
    );
}
fn rows(frame: &mut Frame, app: &mut App, area: Rect, fields: &[(&str, String)]) {
    let cap = usize::from(area.height);
    if cap == 0 {
        return;
    }
    let offset = if app.focus >= cap {
        app.focus + 1 - cap
    } else {
        0
    };
    for (row, (index, (key, value))) in fields.iter().enumerate().skip(offset).take(cap).enumerate()
    {
        let active = index == app.focus;
        let field_rect = rect(area, 0, row as u16, area.width, 1);
        let label = if value.is_empty() {
            "(empty)".into()
        } else {
            clean(value)
        };
        let mark = if active { "› " } else { "  " };
        let style = if active {
            Style::default().fg(TEXT).bg(Color::Rgb(28, 58, 68))
        } else {
            text_color(QUIET)
        };
        frame.render_widget(
            Paragraph::new(format!("{mark}{key}: {label}")).style(style),
            field_rect,
        );
        app.hits.push((field_rect, Hit::Field(index)));
    }
}
fn bench_panel(frame: &mut Frame, app: &mut App, area: Rect) {
    let n = if area.height >= 15 { 7 } else { 6 };
    let [form, chart] = *ls(area, &[Constraint::Length(n), Constraint::Min(1)]) else {
        return;
    };
    let block = panel(" 01   /   Own loopback bench ");
    let inner = block.inner(form);
    frame.render_widget(block, form);
    command(
        frame,
        app,
        &format!("[m] {}", app.form.mode.title()),
        Hit::Mode,
        rect(inner, 1, 0, 15, 1),
    );
    command(
        frame,
        app,
        "[s] Start",
        Hit::Start,
        rect(inner, 17, 0, 10, 1),
    );
    command(frame, app, "[x] Stop", Hit::Stop, rect(inner, 28, 0, 10, 1));
    if !matches!(app.form.mode, BenchMode::Profile) {
        command(
            frame,
            app,
            "[b] Browse",
            Hit::Open,
            rect(inner, 39, 0, 12, 1),
        );
    }
    let formfields = app.form.fields();
    rows(frame, app, rect(inner, 0, 1, inner.width, 2), &formfields);
    if inner.height >= 4 {
        frame.render_widget(
            Paragraph::new("One owned connection · 20 msg/s max · up to 120 s")
                .style(text_color(QUIET)),
            rect(inner, 1, 3, inner.width, 1),
        );
    }
    if inner.height >= 5 {
        let hint = match app.form.mode {
            BenchMode::Profile => format!(
                "{} · Change curve with Enter; then set duration",
                SHAPES[app.form.shape].1
            ),
            BenchMode::Music => "16-bit PCM WAV · Bass 44–156 Hz · local sound needs ffplay".into(),
            BenchMode::Replay => "Run a stored curve without the original track".into(),
        };
        frame.render_widget(
            Paragraph::new(hint).style(text_color(QUIET)),
            rect(inner, 1, 4, inner.width, 1),
        );
    }
    graph(frame, app, chart);
}
fn graph(frame: &mut Frame, app: &App, area: Rect) {
    let outer = panel(" 02   /   Live timeline ");
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    if inner.height == 0 {
        return;
    }
    let v = &app.progress;
    let last = app.chart.last();
    let elapsed = last.map_or(v.elapsed_ms, |s| s.end_ms);
    let phase = if app.running.is_some() && v.audio_started {
        "Audio playing"
    } else if app.running.is_some() {
        "Bench active"
    } else if last.is_some() {
        "Last session"
    } else {
        "Ready"
    };
    let line = format!(
        "{phase}   {:.2}s / {:.2}s   sent {}   missed {}",
        elapsed as f64 / 1000.,
        v.duration_ms as f64 / 1000.,
        app.chart.iter().map(|s| s.sent).sum::<u32>(),
        app.chart.iter().map(|s| s.missed).sum::<u32>()
    );
    frame.render_widget(
        Paragraph::new(line).style(text_color(TEXT)),
        rect(inner, 0, 0, inner.width, 1),
    );
    if inner.height < 4 {
        return;
    }
    let span = usize::from(inner.width.saturating_sub(12)).clamp(1, 512);
    // Keep an absolute time axis throughout the run. Short tracks get enough
    // columns to show their shape; long runs group windows by display column.
    let bins = (v.duration_ms.max(elapsed) / 250).clamp(1, 480) as usize;
    let mut series = vec![[0u64; 3]; bins];
    for (i, sample) in app.chart.iter().enumerate() {
        let bin = (sample.end_ms / 250).saturating_sub(1) as usize;
        if let Some(point) = series.get_mut(bin) {
            *point = [
                u64::from(app.bass.get(i).copied().unwrap_or(0)),
                u64::from(sample.target_msg_per_sec),
                u64::from(sample.sent) * 4,
            ];
        }
    }
    let plot = |channel: usize| {
        (0..span)
            .map(|col| {
                let lo = col * bins / span;
                let hi = ((col + 1) * bins).div_ceil(span).min(bins);
                series[lo..hi].iter().map(|v| v[channel]).max().unwrap_or(0)
            })
            .collect::<Vec<_>>()
    };
    let (bass, plan, actual) = (plot(0), plot(1), plot(2));
    let h = ((inner.height - 1) / 3).clamp(1, 8);
    let parts = [
        (
            "Bass",
            PINK,
            100u64,
            bass,
            format!("{:>3}%", v.bass_percent.unwrap_or(0)),
        ),
        (
            "Plan",
            BLUE,
            20,
            plan,
            format!("{:>2}/s", last.map_or(0, |s| s.target_msg_per_sec)),
        ),
        (
            "Actual",
            AQUA,
            20,
            actual,
            format!("{:>2}/s", last.map_or(0, |s| s.sent * 4)),
        ),
    ];
    for (i, (caption, color, max, points, current)) in parts.into_iter().enumerate() {
        let row = 1 + (i as u16) * h;
        frame.render_widget(
            Paragraph::new(format!("{caption:<6} {current}")).style(text_color(color)),
            rect(inner, 0, row, 12, h),
        );
        frame.render_widget(
            Sparkline::default()
                .data(&points)
                .max(max)
                .style(text_color(color)),
            rect(inner, 12, row, inner.width, h),
        );
    }
}
fn tool_panel(frame: &mut Frame, app: &mut App, area: Rect) {
    let area = if area.width >= 78 {
        let chunks = Layout::horizontal([Constraint::Length(30), Constraint::Min(1)]).split(area);
        let catalog = panel(" Tools catalog ");
        let inner = catalog.inner(chunks[0]);
        frame.render_widget(catalog, chunks[0]);
        let visible = usize::from(inner.height);
        let first = app.operation.saturating_add(1).saturating_sub(visible);
        for (row, (i, op)) in tools::OPERATIONS
            .iter()
            .enumerate()
            .skip(first)
            .take(visible)
            .enumerate()
        {
            let at = rect(inner, 0, row as u16, inner.width, 1);
            let style = if i == app.operation {
                Style::default().fg(BG).bg(AQUA)
            } else {
                text_color(TEXT)
            };
            frame.render_widget(
                Paragraph::new(format!("{:>2}  {}", i + 1, op.title)).style(style),
                at,
            );
            app.hits.push((at, Hit::Tool(i)));
        }
        chunks[1]
    } else {
        area
    };
    let block = panel(" 02   /   Diagnostic tools ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let op = &tools::OPERATIONS[app.operation];
    command(
        frame,
        app,
        &format!(
            "[m] {}  ({}/{})",
            op.title,
            app.operation + 1,
            tools::OPERATIONS.len()
        ),
        Hit::Mode,
        rect(inner, 1, 0, inner.width, 1),
    );
    command(frame, app, "[s] Run", Hit::Start, rect(inner, 1, 1, 11, 1));
    command(frame, app, "[x] Stop", Hit::Stop, rect(inner, 13, 1, 10, 1));
    frame.render_widget(
        Paragraph::new("[g] All tools").style(text_color(AQUA)),
        rect(inner, 25, 1, 14, 1),
    );
    let fields = op
        .fields
        .iter()
        .zip(&app.tool_values)
        .map(|(&l, s)| (l, s.clone()))
        .collect::<Vec<_>>();
    rows(
        frame,
        app,
        rect(inner, 0, 3, inner.width, inner.height.saturating_sub(5)),
        &fields,
    );
    if inner.height >= 6 {
        let y = inner.height - 2;
        let line = if op.requires_probe {
            "Probe: one connection and explicit permission."
        } else {
            "Output opens in Sessions. Capture/report tools read saved files only."
        };
        frame.render_widget(
            Paragraph::new(line).style(text_color(QUIET)),
            rect(inner, 1, y, inner.width, 1),
        );
    }
}

fn sessions(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = panel(" 03   /   Session logbook ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.sessions.is_empty() {
        frame.render_widget(
            Paragraph::new("No sessions yet. Start a bench run or diagnostic tool.")
                .style(text_color(QUIET))
                .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    }
    command(
        frame,
        app,
        "[e] Export",
        Hit::Export,
        rect(inner, 1, 0, 12, 1),
    );
    frame.render_widget(
        Paragraph::new("[r] Replay   [p] Save plan").style(text_color(AQUA)),
        rect(inner, 14, 0, 24, 1),
    );
    let max_show = usize::from(inner.height.saturating_sub(4)).clamp(1, 5);
    let first = app.selection.saturating_sub(max_show - 1);
    let mut entries = 0;
    for (line, (i, s)) in app
        .sessions
        .iter()
        .enumerate()
        .skip(first)
        .take(max_show)
        .enumerate()
    {
        let style = if i == app.selection {
            Style::default().fg(BG).bg(AQUA)
        } else {
            text_color(TEXT)
        };
        frame.render_widget(
            Paragraph::new(format!("#{:03} {:<22} {}", s.id, s.title, s.verdict())).style(style),
            rect(inner, 1, 1 + line as u16, inner.width, 1),
        );
        entries += 1;
    }
    let Some(s) = app.sessions.get(app.selection) else {
        return;
    };
    let details = match &s.data {
        Data::Bench(r) => {
            let sent = r.windows.iter().map(|w| w.sent).sum::<u32>();
            let echoed = r.windows.iter().map(|w| w.echoed).sum::<u32>();
            let mut result = format!(
                "Outcome: {:?}\n{} windows  |  {sent} sent  |  {echoed} echoed  |  {} missed\n{} fixture errors  |  audio {}",
                r.verdict,
                r.completed_windows,
                r.missed,
                r.fixture_errors,
                if r.audio_started { "played" } else { "off" }
            );
            if let Some(t) = r.recovery_confirmed_at_ms {
                result.push_str(&format!("\nRecovery confirmed: {:.3}s", t as f64 / 1000.));
            }
            if let Some(t) = r.reconnect_elapsed_ms {
                result.push_str(&format!("\nLocal reconnect: {t} ms"));
            }
            if let Some(d) = &r.drift {
                result.push_str(&format!(
                    "\nSoak RTT drift: {:+.3} ms  |  {:.1} to {:.1} msg/s",
                    d.delta_ms, d.early_echo_msg_per_sec, d.late_echo_msg_per_sec
                ));
            }
            result
        }
        Data::Tool(s) => clean(s),
    };
    let top = (entries + 2).min(inner.height);
    let detail = rect(
        inner,
        1,
        top,
        inner.width.saturating_sub(1),
        inner.height.saturating_sub(top),
    );
    frame.render_widget(
        Paragraph::new(details)
            .wrap(Wrap { trim: false })
            .scroll((app.scroll.min(u16::MAX as usize) as u16, 0)),
        detail,
    );
}
fn centered(area: Rect, max_w: u16, max_h: u16) -> Rect {
    let w = area.width.min(max_w);
    let h = area.height.min(max_h);
    rect(area, (area.width - w) / 2, (area.height - h) / 2, w, h)
}
fn overlay(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(e) = &app.edit {
        let a = centered(area, 72, 7);
        let b = panel(e.kind.label());
        let inner = b.inner(a);
        frame.render_widget(Clear, a);
        frame.render_widget(b, a);
        let limit = usize::from(inner.width.saturating_sub(3));
        let suffix = e
            .text
            .chars()
            .rev()
            .take(limit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        frame.render_widget(
            Paragraph::new(format!("› {suffix}▏")).style(text_color(TEXT)),
            rect(inner, 0, 1, inner.width, 1),
        );
        frame.render_widget(
            Paragraph::new("Enter: apply   Esc: cancel   Ctrl+U: clear").style(text_color(QUIET)),
            rect(inner, 0, 3, inner.width, 1),
        );
    }
    if let Some(p) = &app.picker {
        let a = centered(area, 76, 16);
        let b = panel(if p.wav {
            " WAV browser "
        } else {
            " Plan browser "
        });
        let inner = b.inner(a);
        frame.render_widget(Clear, a);
        frame.render_widget(b, a);
        frame.render_widget(
            Paragraph::new(clean(&p.directory.display().to_string())).style(text_color(QUIET)),
            rect(inner, 1, 0, inner.width, 1),
        );
        let n = usize::from(inner.height.saturating_sub(3));
        let begin = p.focus.saturating_add(1).saturating_sub(n);
        for (row, (i, (path, dir))) in p.items.iter().enumerate().skip(begin).take(n).enumerate() {
            let item = if i == 0 && p.directory.parent() == Some(path.as_path()) {
                "../".into()
            } else {
                format!(
                    "{}{}",
                    clean(&path.file_name().unwrap_or_default().to_string_lossy()),
                    if *dir { "/" } else { "" }
                )
            };
            let style = if i == p.focus {
                Style::default().fg(BG).bg(AQUA)
            } else {
                text_color(TEXT)
            };
            frame.render_widget(
                Paragraph::new(item).style(style),
                rect(inner, 1, 1 + row as u16, inner.width, 1),
            );
        }
        if inner.height > 0 {
            frame.render_widget(
                Paragraph::new("Arrows: choose   Enter: open or select   Esc: cancel")
                    .style(text_color(QUIET)),
                rect(inner, 1, inner.height - 1, inner.width, 1),
            );
        }
    }
    if let Some(selected) = app.tool_menu {
        let a = centered(area, 60, 16);
        let block = panel(" Choose a diagnostic tool ");
        let box_area = block.inner(a);
        frame.render_widget(Clear, a);
        frame.render_widget(block, a);
        let n = usize::from(box_area.height.saturating_sub(1));
        let offset = selected.saturating_add(1).saturating_sub(n);
        for (row, (i, op)) in tools::OPERATIONS
            .iter()
            .enumerate()
            .skip(offset)
            .take(n)
            .enumerate()
        {
            let style = if i == selected {
                Style::default().bg(AQUA).fg(BG)
            } else {
                text_color(TEXT)
            };
            frame.render_widget(
                Paragraph::new(format!("{:>2}  {}", i + 1, op.title)).style(style),
                rect(box_area, 1, row as u16, box_area.width, 1),
            );
        }
        if box_area.height > 0 {
            frame.render_widget(
                Paragraph::new("Arrows: choose   Enter: select   Esc: cancel")
                    .style(text_color(QUIET)),
                rect(box_area, 1, box_area.height - 1, box_area.width, 1),
            );
        }
    }
    if app.confirm {
        let a = centered(area, 76, 7);
        let p = panel(" Authorize one remote probe ");
        frame.render_widget(Clear, a);
        frame.render_widget(Paragraph::new("Run only against a permitted endpoint. This check opens one connection; it is not a load test.\n\n[y] Run once   [Esc] Cancel")
            .wrap(Wrap{trim:true}).block(p),a);
    }
}
pub(super) fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.hits.clear();
    frame.render_widget(
        Block::default().style(Style::default().bg(BG).fg(TEXT)),
        area,
    );
    let header = if !cfg!(feature = "diagnostic-container") && area.width < 56 {
        4
    } else {
        3
    };
    let [h, b, f] = *ls(
        area,
        &[
            Constraint::Length(header),
            Constraint::Min(1),
            Constraint::Length(3),
        ],
    ) else {
        return;
    };
    tabs(frame, app, h);
    match app.tab {
        Tab::Bench => bench_panel(frame, app, b),
        Tab::Tools => tool_panel(frame, app, b),
        Tab::Sessions => sessions(frame, app, b),
    }
    footer(frame, app, f);
    overlay(frame, app, area);
}
