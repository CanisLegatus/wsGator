use std::{
    io::{self, IsTerminal},
    ops::ControlFlow,
    task::Poll,
};

use crossterm::{
    cursor::Show,
    event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use futures::StreamExt;
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::Line,
    widgets::Paragraph,
};

#[derive(Clone)]
pub struct ArchiveEntry {
    /// Escaped, single-line display label supplied by the caller.
    pub display_name: String,
    pub status: &'static str,
    /// Percentage on the 0–100 scale.
    pub coverage_pct: Option<f64>,
    pub errors: Option<u128>,
    pub p95_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveSelection {
    /// Zero-based index in the input slice.
    pub current: usize,
    /// Zero-based index in the input slice, if marked.
    pub baseline: Option<usize>,
}

pub struct ArchiveView {
    entries: Vec<ArchiveEntry>,
    current: usize,
    baseline: Option<usize>,
    offset: usize,
    no_color: bool,
}

impl ArchiveView {
    pub fn new(entries: &[ArchiveEntry], no_color: bool) -> Self {
        Self {
            entries: entries.to_vec(),
            current: 0,
            baseline: None,
            offset: 0,
            no_color,
        }
    }

    #[cfg(not(feature = "diagnostic-container"))]
    pub(crate) fn click(&mut self, row: u16) {
        if row > 0 {
            let i = self.offset + usize::from((row - 1) / 3);
            if i < self.entries.len() {
                self.current = i;
            }
        }
    }
    pub fn key(&mut self, key: KeyEvent) -> ControlFlow<Option<ArchiveSelection>> {
        if key.kind == KeyEventKind::Release {
            return ControlFlow::Continue(());
        }
        if matches!(key.code, KeyCode::Char('c' | 'C'))
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            return ControlFlow::Break(None);
        }
        if key.modifiers != KeyModifiers::NONE {
            return ControlFlow::Continue(());
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return ControlFlow::Break(None),
            KeyCode::Up => self.current = self.current.saturating_sub(1),
            KeyCode::Down => {
                self.current = (self.current + 1).min(self.entries.len().saturating_sub(1));
            }
            KeyCode::Char('b') if key.kind == KeyEventKind::Press && !self.entries.is_empty() => {
                self.baseline = (self.baseline != Some(self.current)).then_some(self.current);
            }
            KeyCode::Enter if !self.entries.is_empty() => {
                return ControlFlow::Break(Some(ArchiveSelection {
                    current: self.current,
                    baseline: self.baseline,
                }));
            }
            _ => (),
        }
        ControlFlow::Continue(())
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        self.draw_in(frame, frame.area());
    }
    pub(crate) fn draw_in(&mut self, frame: &mut Frame, area: Rect) {
        let [header, list, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);
        let accent = if self.no_color {
            Style::default()
        } else {
            Style::default()
                .fg(Color::Rgb(73, 218, 230))
                .add_modifier(Modifier::BOLD)
        };
        let base = self.baseline.map_or("-".into(), |i| format!("#{}", i + 1));
        frame.render_widget(
            Paragraph::new(format!("wsGator / ARCHIVE  Base {base}")).style(accent),
            header,
        );
        frame.render_widget(
            Paragraph::new("↑/↓ Move  Enter Open  b Base  Esc/q Exit"),
            footer,
        );
        if self.entries.is_empty() {
            frame.render_widget(Paragraph::new("No saved runs"), list);
            return;
        }
        if list.is_empty() {
            return;
        }

        let visible = usize::from(list.height / 3).max(1);
        self.offset = self
            .offset
            .min(self.current)
            .max((self.current + 1).saturating_sub(visible))
            .min(self.entries.len().saturating_sub(visible));
        for (row, entry) in self.entries[self.offset..].iter().take(visible).enumerate() {
            let index = self.offset + row;
            let selected = index == self.current;
            let cursor = if selected { '>' } else { ' ' };
            let mark = if self.baseline == Some(index) {
                'B'
            } else {
                ' '
            };
            let name = single_line(&entry.display_name);
            let status = single_line(entry.status);
            let coverage = entry
                .coverage_pct
                .map_or("-".into(), |v| format!("{v:.1}%"));
            let errors = entry.errors.map_or("-".into(), |v| v.to_string());
            let p95 = match entry.p95_ms {
                Some(v) if v.abs() >= 100_000.0 => format!("{v:.2e}ms"),
                Some(v) => format!("{v:.2}ms"),
                None => "-".into(),
            };
            let row_y = (row * 3) as u16;
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(format!("{cursor}{mark} #{} {name}", index + 1))
                        .style(if selected { accent } else { Style::default() }),
                    Line::from(format!("   cov {coverage}  {status}")).style(
                        if !self.no_color && matches!(entry.status, "GATE FAIL" | "FAILED") {
                            Style::default().fg(Color::Rgb(255, 113, 143))
                        } else {
                            Style::default()
                        },
                    ),
                    Line::from(format!("err {errors}  p95 {p95}")),
                ]),
                Rect::new(
                    list.x,
                    list.y + row_y,
                    list.width,
                    (list.height - row_y).min(3),
                ),
            );
        }
    }
}

fn single_line(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            escaped.extend(ch.escape_default());
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

struct TerminalSession;

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        let _ = execute!(io::stdout(), Show);
        let _ = disable_raw_mode();
    }
}

/// Runs the picker in a standalone terminal session. Exit keys return `Ok(None)`.
pub async fn select_archive(entries: &[ArchiveEntry]) -> io::Result<Option<ArchiveSelection>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other("Archive selection requires a terminal"));
    }
    let mut view = ArchiveView::new(
        entries,
        std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()),
    );
    let interrupt = tokio::signal::ctrl_c();
    tokio::pin!(interrupt);
    if let Poll::Ready(result) = futures::poll!(&mut interrupt) {
        result?;
        return Ok(None);
    }
    enable_raw_mode()?;
    let _session = TerminalSession;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut input = EventStream::new();
    loop {
        terminal.draw(|frame| view.draw(frame))?;
        let event = tokio::select! {
            result = &mut interrupt => {
                result?;
                return Ok(None);
            }
            event = input.next() => event.transpose()?,
        };
        match event {
            Some(Event::Key(key)) => {
                if let ControlFlow::Break(result) = view.key(key) {
                    return Ok(result);
                }
            }
            Some(_) => (),
            None => return Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn entry(display_name: &str) -> ArchiveEntry {
        ArchiveEntry {
            display_name: display_name.into(),
            status: "complete",
            coverage_pct: Some(97.5),
            errors: Some(2),
            p95_ms: Some(12.34),
        }
    }

    fn press(view: &mut ArchiveView, code: KeyCode) -> ControlFlow<Option<ArchiveSelection>> {
        view.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn selects_in_input_order_and_toggles_baseline() {
        let entries = [entry("first"), entry("second")];
        let mut view = ArchiveView::new(&entries, true);
        let _ = press(&mut view, KeyCode::Up);
        let _ = press(&mut view, KeyCode::Char('b'));
        let _ = press(&mut view, KeyCode::Down);
        let _ = press(&mut view, KeyCode::Down);
        assert_eq!(
            press(&mut view, KeyCode::Enter),
            ControlFlow::Break(Some(ArchiveSelection {
                current: 1,
                baseline: Some(0)
            })),
        );
        let _ = press(&mut view, KeyCode::Char('b'));
        let _ = press(&mut view, KeyCode::Char('b'));
        assert_eq!(
            press(&mut view, KeyCode::Enter),
            ControlFlow::Break(Some(ArchiveSelection {
                current: 1,
                baseline: None
            })),
        );
    }

    #[test]
    fn cancels_and_ignores_release_and_empty_selection() {
        let mut view = ArchiveView::new(&[], true);
        assert_eq!(press(&mut view, KeyCode::Enter), ControlFlow::Continue(()));
        assert_eq!(
            press(&mut view, KeyCode::Char('b')),
            ControlFlow::Continue(())
        );
        let release = KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        assert_eq!(view.key(release), ControlFlow::Continue(()));
        assert_eq!(press(&mut view, KeyCode::Esc), ControlFlow::Break(None));
        assert_eq!(
            press(&mut view, KeyCode::Char('q')),
            ControlFlow::Break(None)
        );
        assert_eq!(
            view.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            ControlFlow::Break(None),
        );
    }

    #[test]
    fn draws_and_scrolls_at_40_columns_without_color() {
        let entries = [
            entry("first"),
            entry(r"saved\nrun with a long display name 界界"),
        ];
        let mut view = ArchiveView::new(&entries, true);
        let _ = press(&mut view, KeyCode::Down);
        let _ = press(&mut view, KeyCode::Char('b'));
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();
        terminal.draw(|frame| view.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let screen = buffer
            .content
            .chunks(40)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        assert!(screen[0].contains("Base #2"));
        assert!(screen[1].starts_with(r">B #2 saved\nrun"));
        assert!(screen[2].contains("cov 97.5%  complete"));
        assert!(screen[3].contains("err 2  p95 12.34ms"));
        assert!(screen[4].contains("Esc/q Exit"));
        assert!(
            buffer
                .content
                .iter()
                .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset)
        );
    }
}
