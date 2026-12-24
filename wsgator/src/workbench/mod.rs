//! One terminal home for diagnostic actions and the bounded local bench.
mod tools;
mod view;

use crate::bench::{self, Input, Report, Sample, Shape, Update};
use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
        MouseEventKind,
    },
    execute,
};
use futures::StreamExt;
use ratatui::{DefaultTerminal, layout::Rect};
use std::{
    collections::VecDeque,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle};
use tokio_util::sync::CancellationToken;

const SHAPES: [(Shape, &str); 9] = [
    (Shape::Flat, "Flat"),
    (Shape::Ramp, "Ramp"),
    (Shape::Steps, "Steps"),
    (Shape::PeakRecovery, "Peak recovery"),
    (Shape::Wave, "Wave"),
    (Shape::Log, "Log"),
    (Shape::Exp, "Exp"),
    (Shape::Soak, "Soak"),
    (Shape::Reconnect, "Reconnect"),
];
const LIMIT_INPUT: usize = 4096;
const MAX_SESSIONS: usize = 20;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Bench,
    Tools,
    Sessions,
}
#[derive(Clone, Copy)]
enum BenchMode {
    Profile,
    Music,
    Replay,
}
impl BenchMode {
    fn title(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Music => "Music",
            Self::Replay => "Replay",
        }
    }
    fn next(self) -> Self {
        match self {
            Self::Profile => Self::Music,
            Self::Music => Self::Replay,
            Self::Replay => Self::Profile,
        }
    }
}

struct BenchForm {
    mode: BenchMode,
    shape: usize,
    duration: String,
    wav: String,
    replay: String,
    no_audio: bool,
}
impl Default for BenchForm {
    fn default() -> Self {
        Self {
            mode: BenchMode::Profile,
            shape: 0,
            duration: String::new(),
            wav: "bass-demo.wav".into(),
            replay: String::new(),
            no_audio: false,
        }
    }
}
impl BenchForm {
    fn count(&self) -> usize {
        if matches!(self.mode, BenchMode::Replay) {
            1
        } else {
            2
        }
    }
    fn fields(&self) -> Vec<(&'static str, String)> {
        match self.mode {
            BenchMode::Profile => vec![
                ("Curve", SHAPES[self.shape].1.into()),
                (
                    "Duration (s)",
                    if self.duration.is_empty() {
                        if self.shape == 7 {
                            "60 (default)".into()
                        } else {
                            "12 (default)".into()
                        }
                    } else {
                        self.duration.clone()
                    },
                ),
            ],
            BenchMode::Music => vec![
                ("WAV path", self.wav.clone()),
                (
                    "Playback",
                    (if self.no_audio {
                        "Off (silent analysis)"
                    } else {
                        "On (ffplay)"
                    })
                    .into(),
                ),
            ],
            BenchMode::Replay => vec![("Plan path", self.replay.clone())],
        }
    }
    fn input(&self) -> Result<Input, String> {
        match self.mode {
            BenchMode::Profile => {
                let seconds = if self.duration.trim().is_empty() {
                    None
                } else {
                    Some(
                        self.duration
                            .trim()
                            .parse::<u16>()
                            .map_err(|_| "Duration must be a whole number of seconds")?,
                    )
                };
                if seconds.is_some_and(|s| !(4..=120).contains(&s) || (self.shape == 7 && s < 30)) {
                    return Err(
                        "Duration: 4–120 s for profiles; soak requires at least 30 s".into(),
                    );
                }
                Ok(Input::Profile {
                    shape: SHAPES[self.shape].0,
                    seconds,
                })
            }
            BenchMode::Music => Ok(Input::Music {
                wav: checked_path(&self.wav)?,
                no_audio: self.no_audio,
            }),
            BenchMode::Replay => Ok(Input::Replay {
                plan: checked_path(&self.replay)?,
            }),
        }
    }
}

fn checked_path(value: &str) -> Result<PathBuf, String> {
    let v = value.trim();
    if v.is_empty() {
        Err("Choose a local file or enter its path".into())
    } else if v.contains("://") || v.contains(|ch: char| ch.is_control()) {
        Err("Paths must be local and contain no control characters".into())
    } else {
        Ok(PathBuf::from(v))
    }
}

enum EditKind {
    Duration,
    Wav,
    Replay,
    Tool(usize),
    Export,
    SavePlan,
}
impl EditKind {
    fn label(&self) -> &'static str {
        match self {
            Self::Duration => "Duration (seconds)",
            Self::Wav => "WAV path",
            Self::Replay => "Plan path",
            Self::Tool(_) => "Tool parameter",
            Self::Export => "Export result",
            Self::SavePlan => "Save replay plan",
        }
    }
}
struct Editor {
    kind: EditKind,
    text: String,
}
struct Picker {
    directory: PathBuf,
    items: Vec<(PathBuf, bool)>,
    focus: usize,
    wav: bool,
}
impl Picker {
    fn open(from: &str, wav: bool) -> Result<Self, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let initial = Path::new(from)
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
            .unwrap_or(&cwd);
        Self::at(initial, wav)
    }
    fn at(path: &Path, wav: bool) -> Result<Self, String> {
        let directory = path
            .canonicalize()
            .map_err(|e| format!("Cannot open directory: {e}"))?;
        let mut items: Vec<_> = std::fs::read_dir(&directory)
            .map_err(|e| format!("Cannot list directory: {e}"))?
            .take(512)
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let t = entry.file_type().ok()?;
                let p = entry.path();
                let ext = if wav { "wav" } else { "json" };
                if t.is_dir()
                    || (t.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)))
                {
                    Some((p, t.is_dir()))
                } else {
                    None
                }
            })
            .collect();
        items.sort_by(|(a, ad), (b, bd)| bd.cmp(ad).then(a.cmp(b)));
        if let Some(parent) = directory.parent() {
            items.insert(0, (parent.to_path_buf(), true));
        }
        Ok(Self {
            directory,
            items,
            focus: 0,
            wav,
        })
    }
}

enum Data {
    Bench(Box<Report>),
    Tool(String),
}
struct Session {
    id: u64,
    title: String,
    data: Data,
}
impl Session {
    fn verdict(&self) -> String {
        match &self.data {
            Data::Bench(r) => format!("{:?}", r.verdict),
            Data::Tool(_) => "Finished".into(),
        }
    }
}

enum JobResult {
    Bench(Box<Report>),
    Tool(String),
}
struct Running {
    stop: CancellationToken,
    task: JoinHandle<Result<JobResult, String>>,
    watch: Option<watch::Receiver<Update>>,
    title: String,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}
#[derive(Clone, Copy)]
enum Hit {
    Tab(Tab),
    Field(usize),
    Mode,
    Start,
    Stop,
    Open,
    Export,
    Native,
    Tool(usize),
}
#[derive(Clone, Copy)]
enum ScreenExit {
    Quit,
    Native,
}

struct App {
    tab: Tab,
    form: BenchForm,
    operation: usize,
    tool_values: Vec<String>,
    focus: usize,
    edit: Option<Editor>,
    picker: Option<Picker>,
    tool_menu: Option<usize>,
    confirm: bool,
    notice: String,
    running: Option<Running>,
    progress: Update,
    chart: Vec<Sample>,
    bass: Vec<u8>,
    sessions: VecDeque<Session>,
    selection: usize,
    scroll: usize,
    next_id: u64,
    hits: Vec<(Rect, Hit)>,
}
impl App {
    fn new() -> Self {
        Self {
            tab: Tab::Bench,
            form: BenchForm::default(),
            operation: 0,
            tool_values: vec![String::new(); tools::OPERATIONS[0].fields.len()],
            focus: 0,
            edit: None,
            picker: None,
            tool_menu: None,
            confirm: false,
            notice: "Choose an action. Bench traffic never leaves its built-in fixture.".into(),
            running: None,
            progress: Update::default(),
            chart: Vec::new(),
            bass: Vec::new(),
            sessions: VecDeque::new(),
            selection: 0,
            scroll: 0,
            next_id: 1,
            hits: Vec::new(),
        }
    }
    fn tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.focus = 0;
        self.confirm = false;
        self.scroll = 0;
    }
    fn field_count(&self) -> usize {
        match self.tab {
            Tab::Bench => self.form.count(),
            Tab::Tools => tools::OPERATIONS[self.operation].fields.len(),
            Tab::Sessions => self.sessions.len(),
        }
    }
    fn focus_next(&mut self, backwards: bool) {
        let n = self.field_count();
        if n == 0 {
            return;
        }
        if self.tab == Tab::Sessions {
            self.selection = if backwards {
                self.selection.saturating_sub(1)
            } else {
                (self.selection + 1).min(n - 1)
            };
            self.scroll = 0;
        } else {
            self.focus = if backwards {
                (n + self.focus - 1) % n
            } else {
                (self.focus + 1) % n
            };
        }
    }
    fn select_tool(&mut self, index: usize) {
        if self.running.is_none() && self.operation != index {
            self.operation = index;
            self.tool_values = vec![String::new(); tools::OPERATIONS[index].fields.len()];
            self.focus = 0;
        }
    }
    fn tool_menu_key(&mut self, code: KeyCode) {
        let Some(i) = self.tool_menu else { return };
        match code {
            KeyCode::Esc => self.tool_menu = None,
            KeyCode::Down => self.tool_menu = Some((i + 1).min(tools::OPERATIONS.len() - 1)),
            KeyCode::Up => self.tool_menu = Some(i.saturating_sub(1)),
            KeyCode::Enter => {
                self.select_tool(i);
                self.tool_menu = None;
            }
            _ => {}
        }
    }
    fn change_mode(&mut self, backwards: bool) {
        if self.running.is_some() {
            return;
        }
        match self.tab {
            Tab::Bench => {
                self.form.mode = if backwards {
                    self.form.mode.next().next()
                } else {
                    self.form.mode.next()
                }
            }
            Tab::Tools => {
                let n = tools::OPERATIONS.len();
                self.operation = (self.operation + if backwards { n - 1 } else { 1 }) % n;
                self.tool_values =
                    vec![String::new(); tools::OPERATIONS[self.operation].fields.len()];
            }
            Tab::Sessions => return,
        };
        self.focus = 0;
    }
    fn field(&mut self) {
        if self.running.is_some() {
            return;
        }
        let editor = match self.tab {
            Tab::Bench => match self.form.mode {
                BenchMode::Profile if self.focus == 0 => {
                    self.form.shape = (self.form.shape + 1) % SHAPES.len();
                    return;
                }
                BenchMode::Profile => (EditKind::Duration, self.form.duration.clone()),
                BenchMode::Music if self.focus == 0 => (EditKind::Wav, self.form.wav.clone()),
                BenchMode::Music => {
                    self.form.no_audio = !self.form.no_audio;
                    return;
                }
                BenchMode::Replay => (EditKind::Replay, self.form.replay.clone()),
            },
            Tab::Tools => {
                if let Some(v) = self.tool_values.get(self.focus) {
                    (EditKind::Tool(self.focus), v.clone())
                } else {
                    self.start(false);
                    return;
                }
            }
            Tab::Sessions => {
                self.scroll = 0;
                return;
            }
        };
        self.edit = Some(Editor {
            kind: editor.0,
            text: editor.1,
        });
    }
    fn browse(&mut self) {
        if self.tab != Tab::Bench || self.running.is_some() {
            return;
        }
        let (from, wav) = match self.form.mode {
            BenchMode::Profile => {
                self.notice = "Choose Music or Replay before opening files.".into();
                return;
            }
            BenchMode::Music => (&self.form.wav, true),
            BenchMode::Replay => (&self.form.replay, false),
        };
        match Picker::open(from, wav) {
            Ok(p) => self.picker = Some(p),
            Err(e) => self.notice = e,
        }
    }
    fn browse_key(&mut self, code: KeyCode) {
        if code == KeyCode::Esc {
            self.picker = None;
            return;
        }
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        match code {
            KeyCode::Up => p.focus = p.focus.saturating_sub(1),
            KeyCode::Down => p.focus = (p.focus + 1).min(p.items.len().saturating_sub(1)),
            KeyCode::Enter => {
                if let Some((path, dir)) = p.items.get(p.focus) {
                    if *dir {
                        match Picker::at(path, p.wav) {
                            Ok(next) => self.picker = Some(next),
                            Err(e) => self.notice = e,
                        }
                    } else {
                        if p.wav {
                            self.form.wav = path.to_string_lossy().into_owned();
                        } else {
                            self.form.replay = path.to_string_lossy().into_owned();
                        }
                        self.picker = None;
                    }
                }
            }
            _ => {}
        }
    }
    fn apply_edit(&mut self) {
        let Some(e) = self.edit.take() else { return };
        match e.kind {
            EditKind::Duration => self.form.duration = e.text,
            EditKind::Wav => self.form.wav = e.text,
            EditKind::Replay => self.form.replay = e.text,
            EditKind::Tool(i) => self.tool_values[i] = e.text,
            EditKind::Export | EditKind::SavePlan => {
                let result = checked_path(&e.text).and_then(|path| {
                    let session = self
                        .sessions
                        .get(self.selection)
                        .ok_or("No session to save")?;
                    match (&e.kind, &session.data) {
                        (EditKind::SavePlan, Data::Bench(r)) => r.save_plan(&path)?,
                        (EditKind::SavePlan, Data::Tool(_)) => {
                            return Err("This session has no bench replay plan".into());
                        }
                        (_, Data::Bench(r)) => {
                            let content =
                                serde_json::to_vec_pretty(r.as_ref()).map_err(|e| e.to_string())?;
                            write_new(&path, &content)?;
                        }
                        (_, Data::Tool(result)) => write_new(&path, result.as_bytes())?,
                    }
                    Ok(path)
                });
                self.notice = match result {
                    Ok(p) => format!("Saved {}", p.display()),
                    Err(e) => format!("Not saved: {e}"),
                };
            }
        }
    }
    fn editing(&mut self, key: KeyEvent) {
        let Some(e) = self.edit.as_mut() else { return };
        match key.code {
            KeyCode::Esc => {
                self.edit = None;
            }
            KeyCode::Enter => self.apply_edit(),
            KeyCode::Backspace => {
                e.text.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => e.text.clear(),
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && !c.is_control()
                    && e.text.len() + c.len_utf8() <= LIMIT_INPUT =>
            {
                e.text.push(c)
            }
            _ => {}
        }
    }
    fn paste(&mut self, text: &str) {
        if let Some(e) = self.edit.as_mut() {
            for c in text.chars().filter(|c| !c.is_control()) {
                if e.text.len() + c.len_utf8() > LIMIT_INPUT {
                    break;
                }
                e.text.push(c);
            }
        }
    }
    fn begin_bench(&mut self, input: Input, title: String) {
        let stop = CancellationToken::new();
        let token = stop.clone();
        let (publish, watch) = watch::channel(Update::default());
        let task = tokio::spawn(async move {
            bench::interactive(input, token, publish)
                .await
                .map(|r| JobResult::Bench(Box::new(r)))
        });
        self.progress = Update::default();
        self.chart.clear();
        self.bass.clear();
        self.notice = format!("Running {title} on the built-in loopback. [x] Stop");
        self.running = Some(Running {
            stop,
            task,
            watch: Some(watch),
            title,
        });
        self.tab(Tab::Bench);
    }
    fn start(&mut self, permit: bool) {
        if self.running.is_some() {
            return;
        }
        match self.tab {
            Tab::Bench => match self.form.input() {
                Ok(i) => {
                    let title = if matches!(self.form.mode, BenchMode::Profile) {
                        SHAPES[self.form.shape].1.into()
                    } else {
                        self.form.mode.title().into()
                    };
                    self.begin_bench(i, title);
                }
                Err(e) => self.notice = e,
            },
            Tab::Tools => {
                let op = &tools::OPERATIONS[self.operation];
                let idx = self.operation;
                let values = self.tool_values.clone();
                if op.requires_probe && !permit {
                    self.confirm = true;
                    self.notice =
                        "Confirm one authorized WebSocket check with [y]; Esc cancels.".into();
                    return;
                }
                if op.requires_probe {
                    self.tool_values.fill(String::new());
                }
                let task = tokio::spawn(async move {
                    tools::run(idx, &values, permit).await.map(JobResult::Tool)
                });
                self.running = Some(Running {
                    stop: CancellationToken::new(),
                    task,
                    watch: None,
                    title: op.title.into(),
                });
                self.notice = format!("Running {}. [x] Stop", op.title);
            }
            Tab::Sessions => self.replay(),
        }
    }
    fn stop(&mut self) {
        if let Some(j) = self.running.as_mut() {
            j.stop.cancel();
            if j.watch.is_none() {
                j.task.abort();
            }
            self.notice = "Stopping…".into();
        }
    }
    fn save(&mut self, plan: bool) {
        let Some(s) = self
            .sessions
            .get(self.selection)
            .filter(|_| self.tab == Tab::Sessions)
        else {
            self.notice = "Open Sessions and select a result to export.".into();
            return;
        };
        if plan && !matches!(&s.data, Data::Bench(_)) {
            self.notice = "This session has no bench replay plan.".into();
            return;
        }
        let kind = if plan {
            EditKind::SavePlan
        } else {
            EditKind::Export
        };
        let suffix = if matches!(&s.data, Data::Bench(_)) {
            "json"
        } else {
            "txt"
        };
        let text = if plan {
            format!("wsgator-plan-{}.json", s.id)
        } else {
            format!("wsgator-session-{}.{suffix}", s.id)
        };
        self.edit = Some(Editor { kind, text });
    }
    fn replay(&mut self) {
        if self.running.is_some() {
            self.notice = "Stop the current action before replay.".into();
            return;
        }
        if let Some(s) = self.sessions.get(self.selection) {
            if let Data::Bench(r) = &s.data {
                let input = r.replay_input();
                let title = format!("Replay #{}", s.id);
                self.begin_bench(input, title);
            } else {
                self.notice = "Only bench plans can be replayed.".into();
            }
        }
    }
    async fn observe(&mut self) {
        if let Some(job) = self.running.as_mut() {
            if let Some(w) = &mut job.watch
                && w.has_changed().unwrap_or(true)
            {
                let v = w.borrow_and_update().clone();
                if let Some(sample) = &v.sample
                    && self.chart.last().is_none_or(|s| s.end_ms < sample.end_ms)
                {
                    if self.chart.len() == 480 {
                        self.chart.remove(0);
                        self.bass.remove(0);
                    }
                    self.chart.push(sample.clone());
                    self.bass.push(v.bass_percent.unwrap_or(0));
                }
                self.progress = v;
            }
            if !job.task.is_finished() {
                return;
            }
        } else {
            return;
        }
        let mut job = self.running.take().unwrap();
        let title = job.title.clone();
        let data = match (&mut job.task).await {
            Ok(Ok(JobResult::Bench(r))) => {
                self.chart.clone_from(&r.windows);
                self.bass = r
                    .windows
                    .iter()
                    .map(|sample| {
                        let i = (sample.end_ms / 250).saturating_sub(1) as usize;
                        r.bass_levels()
                            .and_then(|b| b.get(i))
                            .copied()
                            .unwrap_or_default()
                    })
                    .collect();
                Data::Bench(r)
            }
            Ok(Ok(JobResult::Tool(s))) => Data::Tool(s),
            Ok(Err(_)) | Err(_) if job.stop.is_cancelled() => {
                self.notice = format!("{title}: Interrupted");
                return;
            }
            Ok(Err(e)) => {
                self.notice = format!("{title}: {e}");
                return;
            }
            Err(e) => {
                self.notice = format!("{title}: {e}");
                return;
            }
        };
        self.sessions.push_front(Session {
            id: self.next_id,
            title,
            data,
        });
        self.sessions.truncate(MAX_SESSIONS);
        self.selection = 0;
        self.scroll = 0;
        self.notice = format!(
            "Session saved #{}: {}",
            self.next_id,
            self.sessions[0].verdict()
        );
        self.next_id += 1;
        if matches!(&self.sessions[0].data, Data::Tool(_)) {
            self.tab(Tab::Sessions);
        }
    }
    fn key(&mut self, key: KeyEvent) -> Option<ScreenExit> {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.running.is_some() {
                self.stop();
                return None;
            } else {
                return Some(ScreenExit::Quit);
            }
        }
        if self.edit.is_some() {
            self.editing(key);
            return None;
        }
        if self.picker.is_some() {
            self.browse_key(key.code);
            return None;
        }
        if self.tool_menu.is_some() {
            self.tool_menu_key(key.code);
            return None;
        }
        if self.confirm {
            self.confirm = false;
            if key.code == KeyCode::Char('y') {
                self.start(true);
            } else {
                self.notice = "Probe not run.".into();
            }
            return None;
        }
        match key.code {
            KeyCode::Char('1') => self.tab(Tab::Bench),
            KeyCode::Char('2') => self.tab(Tab::Tools),
            KeyCode::Char('3') => self.tab(Tab::Sessions),
            KeyCode::Char('m') | KeyCode::Right => self.change_mode(false),
            KeyCode::Left => self.change_mode(true),
            KeyCode::Tab | KeyCode::Down => self.focus_next(false),
            KeyCode::BackTab | KeyCode::Up => self.focus_next(true),
            KeyCode::Enter => self.field(),
            KeyCode::Char('s') => self.start(false),
            KeyCode::Char('x') => self.stop(),
            KeyCode::Char('b') => self.browse(),
            KeyCode::Char('g') if self.tab == Tab::Tools && self.running.is_none() => {
                self.tool_menu = Some(self.operation);
            }
            KeyCode::Char('e') => self.save(false),
            KeyCode::Char('p') => self.save(true),
            KeyCode::Char('r') if self.tab == Tab::Sessions => self.replay(),
            KeyCode::PageDown | KeyCode::Char('j') if self.tab == Tab::Sessions => {
                self.scroll = (self.scroll + 5).min(10_000)
            }
            KeyCode::PageUp | KeyCode::Char('k') if self.tab == Tab::Sessions => {
                self.scroll = self.scroll.saturating_sub(5)
            }
            KeyCode::Char('q') => return Some(ScreenExit::Quit),
            KeyCode::Char('d')
                if !cfg!(feature = "diagnostic-container") && self.running.is_none() =>
            {
                return Some(ScreenExit::Native);
            }
            _ => {}
        };
        None
    }
    fn click(&mut self, col: u16, row: u16) -> Option<ScreenExit> {
        if self.edit.is_some() || self.picker.is_some() || self.tool_menu.is_some() || self.confirm
        {
            return None;
        }
        if let Some((_, hit)) = self
            .hits
            .iter()
            .find(|(area, _)| area.contains((col, row).into()))
            .copied()
        {
            match hit {
                Hit::Tab(t) => self.tab(t),
                Hit::Field(i) => {
                    self.focus = i;
                    self.field();
                }
                Hit::Mode => self.change_mode(false),
                Hit::Start => self.start(false),
                Hit::Stop => self.stop(),
                Hit::Open => self.browse(),
                Hit::Export => self.save(false),
                Hit::Native
                    if !cfg!(feature = "diagnostic-container") && self.running.is_none() =>
                {
                    return Some(ScreenExit::Native);
                }
                Hit::Native => {}
                Hit::Tool(index) => self.select_tool(index),
            }
        }
        None
    }
}

fn write_new(path: &Path, content: &[u8]) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(content).map_err(|e| e.to_string())
}

struct Guard(DefaultTerminal);
impl Guard {
    fn open() -> Result<Self, String> {
        let term = Self(ratatui::try_init().map_err(|e| e.to_string())?);
        execute!(io::stdout(), EnableBracketedPaste, EnableMouseCapture)
            .map_err(|e| e.to_string())?;
        Ok(term)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture);
        ratatui::restore();
    }
}

async fn drive(app: &mut App) -> Result<ScreenExit, String> {
    let mut terminal = Guard::open()?;
    let mut input = EventStream::new();
    let mut poll = tokio::time::interval(Duration::from_millis(100));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        app.observe().await;
        terminal
            .0
            .draw(|f| view::draw(f, app))
            .map_err(|e| e.to_string())?;
        let exit = tokio::select! {
            _=poll.tick()=>None,
            signal=tokio::signal::ctrl_c()=>{
                signal.map_err(|e|e.to_string())?;
                Some(ScreenExit::Quit)
            }
            event=input.next()=>match event {
                Some(Ok(Event::Key(key))) if key.kind!=KeyEventKind::Release=>app.key(key),
                Some(Ok(Event::Paste(text)))=>{app.paste(&text);None},
                Some(Ok(Event::Mouse(mouse))) if mouse.kind==MouseEventKind::Down(MouseButton::Left)=>app.click(mouse.column,mouse.row),
                Some(Ok(Event::Mouse(mouse))) if app.edit.is_none() && app.picker.is_none()
                    && matches!(mouse.kind,MouseEventKind::ScrollUp|MouseEventKind::ScrollDown)=>{
                    app.focus_next(mouse.kind==MouseEventKind::ScrollUp);None
                },
                Some(Err(e))=>return Err(e.to_string()),
                None=>return Ok(ScreenExit::Quit),
                _=>None,
            }
        };
        if let Some(exit) = exit {
            return Ok(exit);
        }
    }
}

pub(super) async fn run() -> Result<(), String> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(
            "Interactive mode needs a terminal. Run `wsgator --help` for headless commands.".into(),
        );
    }
    let mut app = App::new();
    loop {
        let exit = drive(&mut app).await;
        if app.running.is_some() {
            app.stop();
            if let Some(mut j) = app.running.take() {
                let _ = tokio::time::timeout(Duration::from_secs(3), &mut j.task).await;
            }
        }
        match exit? {
            ScreenExit::Quit => return Ok(()),
            ScreenExit::Native => {
                #[cfg(not(feature = "diagnostic-container"))]
                {
                    app.notice = match wsgator::tui::run_with_tools(
                        false,
                        None,
                        Some(&mut crate::tools::Tools::default()),
                    )
                    .await
                    {
                        Ok(()) => "Returned from the native deck.".into(),
                        Err(e) => format!("Native deck: {e}"),
                    };
                }
            }
        }
    }
}
