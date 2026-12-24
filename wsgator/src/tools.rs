//! Embedded tool forms. The binary supplies the same parsers and operations as
//! the CLI, while the library owns the only terminal and input stream.
mod picker;
use super::*;
use crossterm::event::{Event, KeyCode as K, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use picker::{Pick, Picker};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    widgets::{Block, Paragraph, Wrap},
};
use std::{ops::ControlFlow, sync::Arc};
use tokio::sync::oneshot;
use wsgator::{report::Report, tui::ToolPanel};

struct Field {
    name: String,
    flag: Option<String>,
    hint: String,
    toggle: bool,
    choices: Vec<String>,
    value: String,
}
impl Field {
    fn is_path(&self) -> bool {
        matches!(
            self.name.as_str(),
            "directory" | "report" | "reports" | "baseline" | "policy" | "input" | "capture"
        )
    }

    fn from_arg(arg: &Arg) -> Self {
        let name = arg.get_id().to_string();
        let hint = match name.as_str() {
            "report" => "File path. Leave empty to use the selected load session.".into(),
            "reports" => "2–32 paths separated by |, baseline first".into(),
            "case" => "Enter cycles healthy, wrong-event and wrong-ack".into(),
            _ => arg.get_help().map(ToString::to_string).unwrap_or_default(),
        };
        Self {
            value: arg
                .get_default_values()
                .first()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    if name == "directory" {
                        ".".into()
                    } else {
                        String::new()
                    }
                }),
            flag: arg.get_long().map(|s| format!("--{s}")),
            toggle: matches!(arg.get_action(), ArgAction::SetTrue),
            choices: arg
                .get_possible_values()
                .iter()
                .map(|v| v.get_name().to_string())
                .collect(),
            name,
            hint,
        }
    }
}
struct Form {
    name: &'static str,
    title: &'static str,
    fields: Vec<Field>,
    focus: usize,
}
impl Form {
    fn new(name: &'static str, title: &'static str, command: Option<Command>) -> Self {
        let mut fields: Vec<_> = command
            .iter()
            .flat_map(|c| c.get_arguments())
            .map(Field::from_arg)
            .collect();
        if !matches!(name, "inspect" | "browse") {
            fields.push(Field {
                name: "save_as".into(),
                flag: None,
                hint: "New file path. Leave empty for preview only.".into(),
                toggle: false,
                choices: vec![],
                value: String::new(),
            });
        }
        Self {
            name,
            title,
            fields,
            focus: 0,
        }
    }
    // Keep positional paths separate from switches, even when filenames
    // start with a dash. Clap still owns conflicts, ranges and required fields.
    fn args(&self) -> Vec<String> {
        let mut args = vec![self.name.to_string()];
        let mut paths = vec![];
        for f in &self.fields {
            if f.name == "save_as" || f.value.is_empty() {
                continue;
            }
            if let Some(flag) = &f.flag {
                if !f.toggle {
                    args.push(format!("{flag}={}", f.value));
                } else if f.value == "true" {
                    args.push(flag.clone());
                }
            } else if f.name == "reports" {
                paths.extend(f.value.split('|').map(|s| s.trim().to_string()));
            } else {
                paths.push(f.value.clone());
            }
        }
        if !paths.is_empty() {
            args.push("--".into());
            args.extend(paths);
        }
        args
    }
    fn destination(&self) -> String {
        self.fields
            .iter()
            .find(|f| f.name == "save_as")
            .map(|f| f.value.clone())
            .unwrap_or_default()
    }
}
fn forms() -> Vec<Form> {
    vec![
        Form::new("probe", "Probe", Some(Probe::command())),
        Form::new("lab", "Lab", Some(Lab::command())),
        Form::new("browse", "Browse", Some(Browse::command())),
        Form::new("inspect", "Inspect", Some(Inspect::command())),
        Form::new("catalog", "Catalog", Some(Catalog::command())),
        Form::new("check", "Check", Some(check::Check::command())),
        Form::new("trend", "Trend", Some(Trend::command())),
        Form::new("recovery", "Recovery", Some(Recovery::command())),
        Form::new("sse", "SSE", Some(Sse::command())),
        Form::new("grpc", "gRPC", Some(GrpcCapture::command())),
        Form::new("session", "Session JSON", None),
        Form::new("digest", "Markdown", Some(Digest::command())),
        Form::new("metrics", "Prometheus", Some(Metrics::command())),
    ]
}

enum ResultView {
    Picker(Picker),
    Text(Output),
    Archive(archive_view::ArchiveView, Vec<PathBuf>),
    Inspect(Box<offline_view::Inspector>),
}
fn inspect(files: ReportPair) -> Result<ResultView, String> {
    offline_view::Inspector::load(&files.report, files.baseline.as_deref())
        .map(|v| ResultView::Inspect(Box::new(v)))
}
fn parse<T: Parser>(args: Vec<String>) -> Result<T, String> {
    T::try_parse_from(args).map_err(|e| e.to_string())
}
fn local(args: Vec<String>, session: Option<Arc<Report>>) -> Result<ResultView, String> {
    let (args, selected) = if matches!(args[0].as_str(), "inspect" | "check" | "digest" | "metrics")
        && !args.iter().any(|a| a == "--")
        && let Some(report) = &session
    {
        let mut args = args;
        // The parsers still validate their options. A placeholder satisfies the
        // positional argument while the operation consumes the selected session.
        args.extend(["--".into(), "selected-session.json".into()]);
        (
            args,
            Some(serde_json::to_vec(report.as_ref()).map_err(|e| e.to_string())?),
        )
    } else {
        (args, None)
    };
    let selected = selected.as_deref();
    let output = match args[0].as_str() {
        "browse" => {
            let b: Browse = parse(args)?;
            let entries = policy_catalog(&b.directory, b.policy.as_deref(), b.problems)?;
            let view = archive_view::ArchiveView::new(
                &archive_labels(&entries),
                std::env::var_os("NO_COLOR").is_some(),
            );
            return Ok(ResultView::Archive(
                view,
                entries.into_iter().map(|(e, _)| e.source_path).collect(),
            ));
        }
        "inspect" => {
            let files = parse::<Inspect>(args)?.files;
            return if let Some(bytes) = selected {
                offline_view::Inspector::from_session(bytes, files.baseline.as_deref())
                    .map(|view| ResultView::Inspect(Box::new(view)))
            } else {
                inspect(files)
            };
        }
        "catalog" => catalog(parse(args)?),
        "check" => check_result(parse(args)?, selected),
        "trend" => trend_summary(parse(args)?),
        "recovery" => recovery(parse(args)?),
        "sse" => sse(parse(args)?),
        "grpc" => grpc_capture_summary(parse(args)?),
        "digest" => {
            let options: Digest = parse(args)?;
            if let Some(current) = selected {
                let baseline = options
                    .files
                    .baseline
                    .as_deref()
                    .map(check::read_local_input)
                    .transpose()?;
                offline(
                    digest::render_markdown(current, baseline.as_deref()).map_err(str::to_string),
                    "digest",
                )
            } else {
                digest_result(options)
            }
        }
        "metrics" => {
            let options: Metrics = parse(args)?;
            if let Some(current) = selected {
                offline(
                    metrics_export::to_prometheus(current).map_err(str::to_string),
                    "metrics",
                )
            } else {
                metrics(options)
            }
        }
        "session" => Output::report(
            serde_json::to_string_pretty(
                session
                    .as_deref()
                    .ok_or("Finish a mission and select it in Sessions first.")?,
            )
            .map_err(|e| e.to_string())?
                + "\n",
            false,
        ),
        _ => return Err("Unknown tool".into()),
    };
    Ok(ResultView::Text(output))
}

fn save(out: &mut Output, path: &str) {
    if path.is_empty() || out.stderr {
        return;
    }
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(out.text.as_bytes()));
    match result {
        Ok(()) => out.text.insert_str(0, &format!("Saved {path}\n")),
        Err(e) => {
            out.code = 2;
            out.text.insert_str(0, &format!("Save failed: {e}\n"));
        }
    }
}

async fn execute(
    args: Vec<String>,
    session: Option<Arc<Report>>,
    path: String,
) -> Result<ResultView, String> {
    let mut result = match args[0].as_str() {
        "probe" => ResultView::Text(run_probe(parse(args)?).await),
        "lab" => ResultView::Text(run_lab(parse(args)?).await),
        _ => tokio::task::spawn_blocking(move || local(args, session))
            .await
            .map_err(|e| e.to_string())??,
    };
    if !path.is_empty() && matches!(result, ResultView::Text(_)) {
        result = tokio::task::spawn_blocking(move || {
            if let ResultView::Text(ref mut out) = result {
                save(out, &path);
            }
            result
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    Ok(result)
}

#[derive(Default)]
struct ToolsState {
    picker: Option<Picker>,
    selected: usize,
    in_form: bool,
    edit: Option<String>,
    session: Option<Arc<Report>>,
    pending: Option<oneshot::Receiver<Result<ResultView, String>>>,
    archive: Option<(archive_view::ArchiveView, Vec<PathBuf>)>,
    inspector: Option<Box<offline_view::Inspector>>,
    result: Option<Output>,
    scroll: u16,
    menu: Rect,
    body: Rect,
    help: bool,
}
#[derive(Default)]
pub(super) struct Tools {
    forms: Vec<Form>,
    state: ToolsState,
}

impl Tools {
    fn start(&mut self, args: Vec<String>, path: String) {
        let s = &mut self.state;
        let (tx, rx) = oneshot::channel();
        s.pending = Some(rx);
        s.result = None;
        s.scroll = 0;
        let session = s.session.clone();
        tokio::spawn(async move {
            let _ = tx.send(execute(args, session, path).await);
        });
    }
    fn read_directory(&mut self, path: PathBuf) {
        let (tx, rx) = oneshot::channel();
        self.state.pending = Some(rx);
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(Picker::read(path).map(ResultView::Picker));
        });
    }
    fn poll(&mut self) {
        let s = &mut self.state;
        let Some(rx) = s.pending.as_mut() else { return };
        match rx.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return,
            Ok(Ok(ResultView::Picker(p))) => s.picker = Some(p),
            Ok(Ok(ResultView::Archive(view, paths))) => s.archive = Some((view, paths)),
            Ok(Ok(ResultView::Inspect(view))) => s.inspector = Some(view),
            Ok(Ok(ResultView::Text(out))) => s.result = Some(out),
            Ok(Err(message)) => s.result = Some(Output::error(message)),
            Err(_) => s.result = Some(Output::error("Tool interrupted".into())),
        }
        s.pending = None;
    }
    fn key(&mut self, key: KeyEvent) -> bool {
        let s = &mut self.state;
        let form = &mut self.forms[s.selected];
        let code = key.code;
        if s.pending.is_some() {
            return true;
        }
        if s.help {
            s.help = false;
            return true;
        }
        if let Some(edit) = &mut s.edit {
            match code {
                K::Esc => s.edit = None,
                K::Enter => form.fields[form.focus].value = s.edit.take().unwrap(),
                K::Backspace => {
                    edit.pop();
                }
                K::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => edit.clear(),
                K::Char(c) if !c.is_control() && edit.len() < 65536 => edit.push(c),
                _ => (),
            }
            return true;
        }
        if matches!(code, K::Char('?') | K::F(1)) {
            s.help = true;
            return true;
        }
        if s.result.is_some() {
            match code {
                K::Esc | K::Char('q') | K::Enter => s.result = None,
                K::Down => s.scroll = s.scroll.saturating_add(1),
                K::Up => s.scroll = s.scroll.saturating_sub(1),
                K::PageDown => s.scroll = s.scroll.saturating_add(10),
                K::PageUp => s.scroll = s.scroll.saturating_sub(10),
                K::Home => s.scroll = 0,
                _ => (),
            }
        } else if let Some(picker) = &mut s.picker {
            match picker.key(code, &mut form.fields[form.focus]) {
                Pick::Read(path) => self.read_directory(path),
                Pick::Close => s.picker = None,
                Pick::Stay => (),
            }
        } else if let Some(view) = &mut s.inspector {
            if view.key(key) {
                s.inspector = None;
            }
        } else if let Some((view, paths)) = &mut s.archive {
            if let ControlFlow::Break(selection) = view.key(key) {
                if let Some(sel) = selection {
                    let files = ReportPair {
                        report: paths[sel.current].clone(),
                        baseline: sel
                            .baseline
                            .filter(|&i| i != sel.current)
                            .map(|i| paths[i].clone()),
                    };
                    let (tx, rx) = oneshot::channel();
                    s.pending = Some(rx);
                    tokio::task::spawn_blocking(move || {
                        let _ = tx.send(inspect(files));
                    });
                } else {
                    s.archive = None;
                }
            }
        } else if matches!(code, K::F(5) | K::Char('r')) {
            let args = form.args();
            let path = form.destination();
            self.start(args, path);
        } else if !s.in_form {
            let n = self.forms.len();
            match code {
                K::Esc | K::Char('q') => return false,
                K::Down | K::Tab => s.selected = (s.selected + 1) % n,
                K::Up | K::BackTab => s.selected = (s.selected + n - 1) % n,
                K::Enter | K::Right => s.in_form = true,
                _ => (),
            }
        } else {
            let n = form.fields.len();
            match code {
                K::F(2) | K::Char('f') if form.fields[form.focus].is_path() => {
                    let value = &form.fields[form.focus].value;
                    let path = Path::new(value.rsplit('|').next().unwrap_or_default());
                    let dir = if form.fields[form.focus].name == "directory" {
                        path
                    } else {
                        path.parent().unwrap_or(Path::new("."))
                    };
                    let dir = if dir.as_os_str().is_empty() {
                        PathBuf::from(".")
                    } else {
                        dir.to_owned()
                    };
                    self.read_directory(dir);
                }
                K::Esc | K::Left | K::Char('q') => s.in_form = false,
                K::Down | K::Tab => form.focus = (form.focus + 1) % n,
                K::Up | K::BackTab => form.focus = (form.focus + n - 1) % n,
                K::Enter | K::Char(' ') => {
                    let field = &mut form.fields[form.focus];
                    if field.toggle {
                        field.value = if field.value == "true" {
                            "false"
                        } else {
                            "true"
                        }
                        .into();
                    } else if !field.choices.is_empty() {
                        let i = field
                            .choices
                            .iter()
                            .position(|c| c == &field.value)
                            .unwrap_or_default();
                        field.value = field.choices[(i + 1) % field.choices.len()].clone();
                    } else {
                        s.edit = Some(field.value.clone());
                    }
                }
                _ => (),
            }
        }
        true
    }
}

const GROUPS: [(usize, &str); 5] = [
    (0, "DIAGNOSTICS"),
    (2, "REPORTS"),
    (5, "ANALYSIS"),
    (8, "PROTOCOLS"),
    (10, "EXPORT"),
];
fn menu_row(i: usize) -> u16 {
    (i + GROUPS.iter().filter(|(start, _)| *start <= i).count()) as u16
}
fn row(area: Rect, y: u16) -> Rect {
    Rect::new(area.x, area.y + y, area.width, 1)
}
fn accent(color: Color) -> Style {
    let style = Style::new().add_modifier(Modifier::BOLD);
    if std::env::var_os("NO_COLOR").is_some() {
        style
    } else {
        style.fg(color)
    }
}
const CYAN: Color = Color::Rgb(73, 218, 230);
const GREEN: Color = Color::Rgb(160, 235, 105);
const RED: Color = Color::Rgb(255, 113, 143);
impl ToolPanel for Tools {
    fn open(&mut self, url: &str, report: Option<Arc<Report>>) {
        if self.forms.is_empty() {
            self.forms = forms();
            if let Ok(mut endpoint) = url::Url::parse(url) {
                endpoint.set_query(None);
                endpoint.set_fragment(None);
                let _ = endpoint.set_username("");
                let _ = endpoint.set_password(None);
                self.forms[0].fields[0].value = endpoint.to_string();
            }
        }
        self.state.session = report;
    }
    fn editing(&self) -> bool {
        self.state.edit.is_some()
    }
    fn event(&mut self, event: Event) -> bool {
        let s = &mut self.state;
        let code = match event {
            Event::Key(k) => return self.key(k),
            Event::Paste(text) => {
                if let Some(edit) = &mut s.edit {
                    edit.extend(
                        text.chars()
                            .filter(|c| !c.is_control())
                            .take(65536usize.saturating_sub(edit.len())),
                    );
                }
                return true;
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::ScrollUp => K::Up,
                MouseEventKind::ScrollDown => K::Down,
                MouseEventKind::Down(MouseButton::Left)
                    if s.edit.is_none() && s.pending.is_none() =>
                {
                    let pos = (m.column, m.row).into();
                    if s.menu.contains(pos) {
                        if let Some(i) =
                            (0..self.forms.len()).find(|&i| s.menu.y + menu_row(i) == m.row)
                        {
                            s.selected = i;
                            s.in_form = true;
                            s.result = None;
                            s.inspector = None;
                            s.archive = None;
                            s.picker = None;
                            s.help = false;
                        }
                        return true;
                    }
                    if !s.body.contains(pos) {
                        return true;
                    }
                    if s.help || s.result.is_some() {
                        K::Esc
                    } else if let Some(picker) = &mut s.picker {
                        picker.click(m.row - s.body.y);
                        return true;
                    } else if s.inspector.is_some() {
                        K::Tab
                    } else if let Some((view, _)) = &mut s.archive {
                        view.click(m.row - s.body.y);
                        return true;
                    } else if m.row == s.body.bottom() - 1 {
                        match m.column - s.body.x {
                            0..=7 => K::F(5),
                            8..=20 => {
                                s.in_form = true;
                                K::Enter
                            }
                            21..=30
                                if s.in_form
                                    && self.forms[s.selected].fields
                                        [self.forms[s.selected].focus]
                                        .is_path() =>
                            {
                                K::F(2)
                            }
                            21..=30 => K::Esc,
                            31..=40
                                if s.in_form
                                    && self.forms[s.selected].fields
                                        [self.forms[s.selected].focus]
                                        .is_path() =>
                            {
                                K::Esc
                            }
                            _ => K::Char('?'),
                        }
                    } else {
                        let Some(i) = (m.row - s.body.y).checked_sub(2) else {
                            return true;
                        };
                        let form = &mut self.forms[s.selected];
                        if i as usize >= form.fields.len() {
                            return true;
                        }
                        s.in_form = true;
                        form.focus = i as usize;
                        K::Enter
                    }
                }
                _ => return true,
            },
            _ => return true,
        };
        self.key(KeyEvent::new(code, KeyModifiers::NONE))
    }
    fn draw(&mut self, frame: &mut Frame, area: Rect) {
        self.poll();
        let s = &mut self.state;
        let [menu, body] =
            Layout::horizontal([Constraint::Length(17), Constraint::Min(1)]).areas(area);
        s.menu = menu;
        s.body = body;
        for (i, form) in self.forms.iter().enumerate() {
            if let Some((_, label)) = GROUPS.iter().find(|(start, _)| *start == i) {
                frame.render_widget(
                    Paragraph::new(*label).style(accent(CYAN)),
                    row(menu, menu_row(i) - 1),
                );
            }
            let line = if i == s.selected {
                Paragraph::new(format!("› {}", form.title)).style(accent(GREEN))
            } else {
                Paragraph::new(format!("  {}", form.title))
            };
            frame.render_widget(line, row(menu, menu_row(i)));
        }
        if s.help {
            frame.render_widget(Paragraph::new("TOOLS / QUICK GUIDE\n\n↑ ↓  Choose tool or field     →  Enter form\nEnter  Edit or toggle         Ctrl+U  Clear\nF5 / r  Run                   Esc  Back\n1–3  Return to load tabs outside the editor\n\nBrowse: b marks a baseline. Enter opens a run.\nInspector: Tab switches overview and errors.\nf / F2  Pick an input file or directory.\nTrend: separate paths with | in comparison order.\nUse only one output format at a time.\nSave as writes a new file, including failed gates.\n\nPress any key to return.").wrap(Wrap{trim:false}),body);
            return;
        }
        if s.pending.is_some() {
            frame.render_widget(Paragraph::new("Running…").style(accent(CYAN)), body);
            return;
        }
        if let Some(out) = &s.result {
            let [title, content, foot] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
            ])
            .areas(body);
            let (label, color) = match out.code {
                0 => ("OK", GREEN),
                1 => ("FAIL", RED),
                _ => ("ERROR", RED),
            };
            frame.render_widget(
                Paragraph::new(format!("{}  /  {label}", self.forms[s.selected].title))
                    .style(accent(color)),
                title,
            );
            let mut lines = Vec::new();
            for line in out.text.lines() {
                let mut start = 0;
                let mut width = 0;
                for (index, c) in line.char_indices() {
                    let size = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
                    if width + size > usize::from(content.width) {
                        lines.push(ratatui::text::Line::from(&line[start..index]));
                        start = index;
                        width = 0;
                    }
                    width += size;
                }
                lines.push(ratatui::text::Line::from(&line[start..]));
            }
            s.scroll = s.scroll.min(
                lines
                    .len()
                    .saturating_sub(content.height as usize)
                    .min(u16::MAX as usize) as u16,
            );
            frame.render_widget(Paragraph::new(lines).scroll((s.scroll, 0)), content);
            frame.render_widget(
                Paragraph::new("↑ ↓  Scroll    PgUp PgDn    Esc  Back"),
                foot,
            );
            return;
        }
        if let Some(picker) = &mut s.picker {
            picker.draw(frame, body);
            return;
        }
        if let Some(view) = &mut s.inspector {
            view.draw_in(frame, body);
            return;
        }
        if let Some((view, _)) = &mut s.archive {
            view.draw_in(frame, body);
            return;
        }
        let form = &self.forms[s.selected];
        if std::env::var_os("NO_COLOR").is_none() {
            frame.render_widget(Block::default().bg(Color::Rgb(13, 22, 34)), body);
        }
        let title = match form.name {
            "trend" => "Trend  /  Text · JSON · HTML · JUnit",
            "session" if s.session.is_none() => "Session JSON  /  No finished run selected",
            "session" => "Session JSON  /  Selected run",
            "digest" => "Markdown  /  Digest",
            "metrics" => "Prometheus  /  Metrics",
            _ => form.title,
        };
        frame.render_widget(
            Paragraph::new(format!(" {title}")).style(accent(CYAN)),
            row(body, 0),
        );
        for (i, f) in form.fields.iter().enumerate() {
            let active = s.in_form && form.focus == i;
            let marker = if active { "›" } else { " " };
            let value = if active && let Some(text) = &s.edit {
                format!("{text}▏")
            } else if f.toggle {
                if f.value == "true" { "[x]" } else { "[ ]" }.into()
            } else if f.value.is_empty() {
                if f.name == "report" && s.session.is_some() {
                    "Selected session".into()
                } else {
                    "—".into()
                }
            } else {
                f.value.clone()
            };
            let label = format!("{marker} {:<27} ", f.name.replace('_', " "));
            let offset = unicode_width::UnicodeWidthStr::width(value.as_str())
                .saturating_sub(usize::from(body.width.saturating_sub(30)))
                .min(u16::MAX as usize);
            let style = if active {
                accent(GREEN)
            } else {
                Style::default()
            };
            let [left, right] = Layout::horizontal([Constraint::Length(30), Constraint::Min(1)])
                .areas(row(body, i as u16 + 2));
            frame.render_widget(Paragraph::new(label).style(style), left);
            frame.render_widget(
                Paragraph::new(value)
                    .style(style)
                    .scroll((0, offset as u16)),
                right,
            );
        }
        let hint: &str = if s.in_form {
            &form.fields[form.focus].hint
        } else {
            match form.name {
                "probe" => "Check that one endpoint connects and answers a WebSocket Ping.",
                "browse" => "Open the report folder and pick a run to inspect.",
                "inspect" => "Review a saved report or the selected load session.",
                "check" => "Apply thresholds to a saved report or the selected load session.",
                "trend" => "Compare a series of saved runs and check for p95 regression.",
                "digest" | "metrics" | "session" => {
                    "Preview the export or set Save as to write it to a file."
                }
                _ => "Choose an action, enter its settings and press F5 to run.",
            }
        };
        frame.render_widget(
            Paragraph::new(hint).wrap(Wrap { trim: false }),
            Rect::new(body.x + 1, body.bottom() - 6, body.width - 2, 4),
        );
        let keys = if s.edit.is_some() {
            " Enter  Accept   Ctrl+U  Clear   Esc  Cancel"
        } else if s.in_form && form.fields[form.focus].is_path() {
            " F5 Run   Enter Edit   f Files   Esc Back   ? Help"
        } else {
            " F5 Run   Enter Edit   Esc Back   ? Help"
        };
        frame.render_widget(
            Paragraph::new(keys).style(accent(CYAN)),
            row(body, body.height - 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_diagnostic_has_a_form_and_all_fields_round_trip() {
        let commands = with_diagnostic_commands(Command::new("test"));
        let expected: BTreeSet<_> = commands.get_subcommands().map(|c| c.get_name()).collect();
        let forms = forms();
        let actual: BTreeSet<_> = forms
            .iter()
            .map(|f| f.name)
            .filter(|&n| n != "session")
            .collect();
        assert_eq!(actual, expected);
        for mut f in forms {
            for field in &mut f.fields {
                field.value = match field.name.as_str() {
                    "reports" => "first file|second file",
                    "save_as" => "local-only",
                    _ if field.toggle => "true",
                    _ => "value",
                }
                .into();
            }
            let args = f.args();
            for field in f.fields {
                if let Some(flag) = field.flag {
                    let expected = if field.toggle {
                        flag
                    } else {
                        format!("{flag}=value")
                    };
                    assert!(args.contains(&expected), "{expected}");
                } else if field.name == "reports" {
                    assert!(args.ends_with(&["first file".into(), "second file".into()]));
                } else if field.name != "save_as" {
                    assert!(args.contains(&field.value));
                }
            }
            assert!(!args.iter().any(|x| x.contains("local-only")));
        }
    }
    #[test]
    fn every_form_draws_at_minimum_size_and_keeps_edits() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut tools = Tools::default();
        tools.open("wss://example.org/socket?token=secret", None);
        assert!(!tools.forms[0].fields[0].value.contains("secret"));
        let mut terminal = Terminal::new(TestBackend::new(72, 24)).unwrap();
        for i in 0..tools.forms.len() {
            tools.state.selected = i;
            tools.state.in_form = true;
            for j in 0..tools.forms[i].fields.len() {
                tools.forms[i].focus = j;
                terminal
                    .draw(|f| tools.draw(f, Rect::new(1, 5, 70, 19)))
                    .unwrap();
            }
        }
        tools.key(KeyEvent::new(K::Enter, KeyModifiers::NONE));
        tools.event(Event::Paste("пример.txt".into()));
        tools.key(KeyEvent::new(K::Enter, KeyModifiers::NONE));
        tools.open("ws://localhost", None);
        assert_eq!(tools.forms.last().unwrap().destination(), "пример.txt");
    }
    #[test]
    fn trend_uses_cli_conflicts_and_emits_html() {
        let mut f = forms().into_iter().find(|f| f.name == "trend").unwrap();
        let set = |f: &mut Form, name: &str, value: &str| {
            f.fields.iter_mut().find(|v| v.name == name).unwrap().value = value.into();
        };
        set(
            &mut f,
            "reports",
            "tests/fixtures/reference-report.json|tests/fixtures/regression-report.json",
        );
        set(&mut f, "html", "true");
        let ResultView::Text(out) = local(f.args(), None).unwrap() else {
            panic!()
        };
        assert_eq!(out.code, 0);
        assert!(out.text.contains("<html"));
        set(&mut f, "json", "true");
        assert!(local(f.args(), None).is_err());
    }
}
