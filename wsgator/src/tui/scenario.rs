use crate::LoadProfile;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Modifier, Style},
    widgets::{Block, Clear, Paragraph},
};

use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
};
use tokio::task::JoinHandle;

#[derive(Clone, Copy)]
enum EditTarget {
    Phase,
    Open,
    Save,
}

#[derive(Serialize, Deserialize)]
struct ScenarioFile {
    load_profile: String,
}

fn read_scenario(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(65_537)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 65_536 {
        return Err("Scenario file exceeds 64 KiB".into());
    }
    let file: ScenarioFile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let profile: LoadProfile = file.load_profile.parse()?;
    if profile.scenario().is_none() {
        return Err("The file must contain a multi-phase scenario".into());
    }
    Ok(profile.to_string())
}

pub(super) struct Builder {
    rows: Vec<String>,
    selected: usize,
    editing: Option<String>,
    error: String,
    target: EditTarget,
    io: Option<JoinHandle<Result<Option<String>, String>>>,
}

impl Builder {
    pub fn new(profile: &str) -> Self {
        let rows = profile
            .strip_prefix("scenario:")
            .map(|body| body.split(',').map(str::to_owned).collect())
            .unwrap_or_else(|| vec!["hold:10@5s:ping".into()]);
        Self {
            rows,
            selected: 0,
            editing: None,
            error: String::new(),
            target: EditTarget::Phase,
            io: None,
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(edit) = &mut self.editing {
            edit.extend(
                text.chars()
                    .filter(|c| !c.is_control())
                    .take(256usize.saturating_sub(edit.len())),
            );
        }
    }

    pub fn key(&mut self, key: KeyEvent, profile: &mut String) -> bool {
        if self.io.is_some() {
            return key.code != KeyCode::Esc;
        }
        if let Some(edit) = &mut self.editing {
            match key.code {
                KeyCode::Esc => self.editing = None,
                KeyCode::Enter => {
                    let input = self.editing.take().unwrap();
                    match self.target {
                        EditTarget::Phase => self.rows[self.selected] = input,
                        EditTarget::Open => {
                            self.io = Some(tokio::task::spawn_blocking(move || {
                                let path = Path::new(&input);
                                if !path.is_file() {
                                    return Err("Choose a regular scenario file".into());
                                }
                                read_scenario(path).map(Some)
                            }))
                        }
                        EditTarget::Save => match self.profile() {
                            Ok(profile) => {
                                self.io = Some(tokio::task::spawn_blocking(move || {
                                    let bytes = serde_json::to_vec_pretty(&ScenarioFile {
                                        load_profile: profile.to_string(),
                                    })
                                    .map_err(|e| e.to_string())?;
                                    let mut file = std::fs::OpenOptions::new()
                                        .write(true)
                                        .create_new(true)
                                        .open(&input)
                                        .map_err(|e| e.to_string())?;
                                    file.write_all(&bytes).map_err(|e| e.to_string())?;
                                    Ok(None)
                                }));
                            }
                            Err(error) => self.error = error,
                        },
                    }
                }
                KeyCode::Backspace => {
                    edit.pop();
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => edit.clear(),
                KeyCode::Char(c) if !c.is_control() && edit.len() < 256 => edit.push(c),
                _ => (),
            }
            return true;
        }

        match key.code {
            KeyCode::Esc => return false,
            KeyCode::F(5) => match self.profile() {
                Ok(value) => {
                    *profile = value.to_string();
                    return false;
                }
                Err(error) => self.error = error,
            },
            KeyCode::Char('o' | 'w') => {
                self.target = if key.code == KeyCode::Char('o') {
                    EditTarget::Open
                } else {
                    EditTarget::Save
                };
                self.error.clear();
                self.editing = Some(String::new());
            }
            KeyCode::Char('x') if self.rows.len() <= 32 => {
                let duplicate = self
                    .rows
                    .iter()
                    .chain(&self.rows)
                    .cloned()
                    .collect::<Vec<_>>();
                match format!("scenario:{}", duplicate.join(",")).parse::<LoadProfile>() {
                    Ok(_) => {
                        self.rows = duplicate;
                        self.error.clear();
                    }
                    Err(e) => self.error = e,
                }
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(self.rows.len() - 1),
            KeyCode::Char('a') if self.rows.len() < 64 => {
                self.rows
                    .insert(self.selected + 1, self.rows[self.selected].clone());
                self.selected += 1;
                self.target = EditTarget::Phase;
                self.editing = Some(self.rows[self.selected].clone());
            }
            KeyCode::Delete if self.rows.len() > 1 => {
                self.rows.remove(self.selected);
                self.selected = self.selected.min(self.rows.len() - 1);
            }
            KeyCode::Char('[') if self.selected > 0 => {
                self.rows.swap(self.selected, self.selected - 1);
                self.selected -= 1;
            }
            KeyCode::Char(']') if self.selected + 1 < self.rows.len() => {
                self.rows.swap(self.selected, self.selected + 1);
                self.selected += 1;
            }
            KeyCode::Enter => {
                self.target = EditTarget::Phase;
                self.editing = Some(self.rows[self.selected].clone());
                self.error.clear();
            }
            _ => (),
        }
        true
    }

    fn profile(&self) -> Result<LoadProfile, String> {
        format!("scenario:{}", self.rows.join(",")).parse()
    }

    pub(crate) async fn poll(&mut self) {
        if self.io.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.io.take().unwrap().await {
                Ok(Ok(Some(profile))) => {
                    *self = Self::new(&profile);
                    self.error = "Scenario loaded".into();
                }
                Ok(Ok(None)) => self.error = "Scenario saved".into(),
                Ok(Err(error)) => self.error = error,
                Err(error) => self.error = error.to_string(),
            }
        }
    }

    pub fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        frame.render_widget(Clear, area);
        let block = Block::bordered().title(" Scenario builder ");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [instructions, rows, preview, footer] = Layout::vertical([
            Constraint::Length(4),
            Constraint::Min(1),
            Constraint::Length(5),
            Constraint::Length(2),
        ])
        .areas(inner);
        frame.render_widget(Paragraph::new("Enter edit     a add     Del remove     [ / ] move     F5 apply     Esc cancel\no open JSON    w save JSON    x duplicate the sequence\nTYPE:CONNECTIONS@DURATION:TRAFFIC\nExamples   hold:200@20s:ping   ramp:400@40s:ping   hold:400@10m:flood/50"),instructions);
        let offset = (self.selected + 1).saturating_sub(usize::from(rows.height));
        let lines = self
            .rows
            .iter()
            .enumerate()
            .skip(offset)
            .map(|(i, row)| {
                let selected = i == self.selected;
                let value = if selected {
                    if matches!(self.target, EditTarget::Phase) {
                        self.editing.as_deref().unwrap_or(row)
                    } else {
                        row
                    }
                } else {
                    row
                };
                ratatui::text::Line::from(format!(
                    "{} {:>2}  {value}",
                    if selected { "›" } else { " " },
                    i + 1
                ))
                .style(if selected {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::default()
                })
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), rows);
        if let Ok(profile) = self.profile()
            && let Some(phases) = profile.scenario()
        {
            let mut points = Vec::new();
            for phase in phases {
                let from = if phase.kind == crate::PhaseKind::Ramp {
                    phase.from
                } else {
                    phase.target
                };
                points.extend([
                    (phase.start.as_secs_f64(), f64::from(from)),
                    (phase.end().as_secs_f64(), f64::from(phase.target)),
                ]);
            }
            let peak = phases.iter().map(|p| p.target).max().unwrap_or(1);
            let duration = phases.last().unwrap().end();
            use ratatui::widgets::{Axis, Chart, Dataset, GraphType};
            frame.render_widget(
                Chart::new(vec![
                    Dataset::default().data(&points).graph_type(GraphType::Line),
                ])
                .block(Block::bordered().title(format!(
                    " Planned connections · peak {peak} · {}",
                    humantime::format_duration(duration)
                )))
                .x_axis(Axis::default().bounds([0., duration.as_secs_f64()]))
                .y_axis(Axis::default().bounds([0., f64::from(peak)])),
                preview,
            );
        }
        let hint = if self.io.is_some() {
            "Working…".into()
        } else if let Some(edit) = &self.editing {
            match self.target {
                EditTarget::Phase => "Enter accepts the row. Ctrl+U clears it.".into(),
                EditTarget::Open => format!("Open JSON file › {edit}"),
                EditTarget::Save => format!("Save to new JSON file › {edit}"),
            }
        } else {
            self.error.clone()
        };
        frame.render_widget(Paragraph::new(hint), footer);
    }
}
