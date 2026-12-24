use super::*;

pub(super) struct Picker {
    directory: PathBuf,
    entries: Vec<(PathBuf, bool)>,
    current: usize,
    offset: usize,
}
impl Picker {
    pub(super) fn read(path: PathBuf) -> Result<Self, String> {
        let directory = path.canonicalize().map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for item in directory.read_dir().map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            let kind = item.file_type().map_err(|e| e.to_string())?;
            if !(kind.is_dir() || kind.is_file())
                || item
                    .file_name()
                    .to_str()
                    .is_none_or(|n| n.chars().any(char::is_control))
            {
                continue;
            }
            entries.push((item.path(), kind.is_dir()));
        }
        entries.sort_by(|(a, x), (b, y)| y.cmp(x).then(a.cmp(b)));
        if let Some(parent) = directory.parent() {
            entries.insert(0, (parent.to_owned(), true));
        }
        Ok(Self {
            directory,
            entries,
            current: 0,
            offset: 0,
        })
    }
    pub(super) fn click(&mut self, y: u16) {
        if y >= 2 {
            let index = self.offset + usize::from(y - 2);
            if index < self.entries.len() {
                self.current = index
            }
        }
    }
    pub(super) fn key(&mut self, code: K, field: &mut Field) -> Pick {
        match code {
            K::Esc => return Pick::Close,
            K::Up => self.current = self.current.saturating_sub(1),
            K::Down => self.current = (self.current + 1).min(self.entries.len().saturating_sub(1)),
            K::Backspace => {
                if let Some(parent) = self.directory.parent() {
                    return Pick::Read(parent.to_owned());
                }
            }
            K::Char(' ') if field.name == "directory" => {
                field.value = self.directory.to_string_lossy().into_owned();
                return Pick::Close;
            }
            K::Enter => {
                if let Some((path, dir)) = self.entries.get(self.current) {
                    if *dir {
                        return Pick::Read(path.clone());
                    }
                    if field.name == "directory" {
                        return Pick::Stay;
                    }
                    let path = path.to_string_lossy();
                    if field.name == "reports" && !field.value.is_empty() {
                        field.value.push('|');
                        field.value.push_str(&path);
                    } else {
                        field.value = path.into_owned();
                    }
                    return Pick::Close;
                }
            }
            _ => (),
        }
        Pick::Stay
    }
    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let height = usize::from(area.height - 3);
        self.offset = self
            .offset
            .min(self.current)
            .max((self.current + 1).saturating_sub(height));
        frame.render_widget(
            Paragraph::new(self.directory.display().to_string()).style(accent(CYAN)),
            row(area, 0),
        );
        for (i, (path, dir)) in self
            .entries
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(height)
        {
            let label = if Some(path.as_path()) == self.directory.parent() {
                "..".into()
            } else {
                path.file_name().unwrap_or_default().to_string_lossy()
            };
            let (marker, style) = if i == self.current {
                ("›", accent(GREEN))
            } else {
                (" ", Style::default())
            };
            let suffix = if *dir { "/" } else { "" };
            frame.render_widget(
                Paragraph::new(format!("{marker} {label}{suffix}")).style(style),
                row(area, 2 + (i - self.offset) as u16),
            );
        }
        frame.render_widget(
            Paragraph::new("Enter Open   Space Use directory   Esc Back"),
            row(area, area.height - 1),
        );
    }
}
pub(super) enum Pick {
    Read(PathBuf),
    Stay,
    Close,
}
