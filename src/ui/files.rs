use std::path::{Path, PathBuf};

const EXTENSIONS: &[&str] = &["nc", "ngc", "gcode", "gc", "g", "tap", "cnc", "txt"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

pub struct Browser {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub error: Option<String>,
}

impl Browser {
    pub fn new(dir: PathBuf) -> Self {
        let mut b = Self {
            dir,
            entries: Vec::new(),
            selected: 0,
            error: None,
        };
        b.refresh();
        b
    }

    pub fn refresh(&mut self) {
        self.entries.clear();
        self.error = None;
        if self.dir.parent().is_some() {
            self.entries.push(Entry {
                name: "..".into(),
                dir: true,
            });
        }
        match std::fs::read_dir(&self.dir) {
            Ok(read) => {
                let mut found: Vec<Entry> = read
                    .filter_map(Result::ok)
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        if name.starts_with('.') {
                            return None;
                        }
                        let dir = e.path().is_dir();
                        (dir || is_gcode(Path::new(&name))).then_some(Entry { name, dir })
                    })
                    .collect();
                found.sort_by(|a, b| {
                    b.dir
                        .cmp(&a.dir)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.entries.extend(found);
            }
            Err(e) => self.error = Some(format!("{}: {e}", self.dir.display())),
        }
        self.selected = self.selected.min(self.entries.len().saturating_sub(1));
    }

    pub fn title(&self) -> String {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match home.as_deref().and_then(|h| self.dir.strip_prefix(h).ok()) {
            Some(rest) if rest.as_os_str().is_empty() => "~".into(),
            Some(rest) => format!("~/{}", rest.display()),
            None => self.dir.display().to_string(),
        }
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let last = self.entries.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
    }

    pub fn up(&mut self) {
        let Some(parent) = self.dir.parent().map(Path::to_path_buf) else {
            return;
        };
        let from = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        self.dir = parent;
        self.selected = 0;
        self.refresh();
        if let Some(from) = from
            && let Some(i) = self.entries.iter().position(|e| e.name == from)
        {
            self.selected = i;
        }
    }

    pub fn open(&mut self) -> Option<PathBuf> {
        let entry = self.entries.get(self.selected)?.clone();
        if entry.name == ".." {
            self.up();
            return None;
        }
        let path = self.dir.join(&entry.name);
        if entry.dir {
            self.dir = path;
            self.selected = 0;
            self.refresh();
            return None;
        }
        Some(path)
    }
}

fn is_gcode(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

impl super::app::App {
    pub(super) fn files_screen(&mut self, ui: &mut egui::Ui) {
        use egui::RichText;

        use super::keys::Action;
        use super::style;

        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(250.0);
                ui.label(RichText::new(self.browser.title()).small().weak());
                if let Some(e) = &self.browser.error {
                    ui.label(RichText::new(e).color(egui::Color32::LIGHT_RED));
                }
                let mut clicked = None;
                egui::ScrollArea::vertical()
                    .id_salt("files")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for (i, entry) in self.browser.entries.iter().enumerate() {
                            let text = if entry.dir {
                                format!("{}/", entry.name)
                            } else {
                                entry.name.clone()
                            };
                            let selected = i == self.browser.selected;
                            let button = egui::Button::selectable(selected, "")
                                .left_text(text)
                                .min_size(egui::vec2(ui.available_width(), 26.0));
                            let r = ui.add(button);
                            if selected {
                                r.scroll_to_me(None);
                            }
                            if r.clicked() {
                                clicked = Some(i);
                            }
                        }
                    });
                if let Some(i) = clicked {
                    self.browser.selected = i;
                    self.act(Action::Enter);
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt("info").show(ui, |ui| {
                ui.vertical(|ui| {
                    let Some(loaded) = &self.loaded else {
                        ui.label(RichText::new("Enter opens a folder or loads a file").weak());
                        return;
                    };
                    let p = &loaded.program;
                    ui.label(RichText::new(&loaded.name).strong());
                    ui.label(format!("{} lines to send", p.lines.len()));
                    if !p.bounds.is_empty() {
                        let s = p.bounds.size();
                        ui.label(format!("size {:.1} x {:.1} x {:.1}", s[0], s[1], s[2]));
                        ui.label(
                            RichText::new(format!(
                                "X {:.2}..{:.2}\nY {:.2}..{:.2}\nZ {:.2}..{:.2}",
                                p.bounds.min[0],
                                p.bounds.max[0],
                                p.bounds.min[1],
                                p.bounds.max[1],
                                p.bounds.min[2],
                                p.bounds.max[2]
                            ))
                            .monospace()
                            .small(),
                        );
                    }
                    ui.label(format!("time ~{}", style::time(p.seconds)));
                    if p.issues.is_empty() {
                        ui.label(RichText::new("no issues").weak());
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "{} issues, {} errors",
                                p.issues.len(),
                                p.errors()
                            ))
                            .color(egui::Color32::from_rgb(255, 183, 77)),
                        );
                        for issue in p.issues.iter().take(3) {
                            ui.label(RichText::new(issue.to_string()).small());
                        }
                    }
                    if ui
                        .add(egui::Button::new("Run screen  Tab").min_size(egui::vec2(120.0, 34.0)))
                        .clicked()
                    {
                        self.act(Action::Screen(super::keys::Screen::Run));
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_dirs_first_and_navigates() {
        let root = std::env::temp_dir().join(format!("ttycnc-browser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        for f in ["b.nc", "A.GCODE", "notes.pdf", ".hidden.nc"] {
            std::fs::write(root.join(f), "").unwrap();
        }
        std::fs::write(root.join("sub/x.nc"), "").unwrap();
        let mut b = Browser::new(root.clone());
        let names: Vec<&str> = b.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["..", "sub", "A.GCODE", "b.nc"]);
        b.selected = 1;
        assert_eq!(b.open(), None);
        assert_eq!(b.dir, root.join("sub"));
        b.move_by(5);
        assert_eq!(b.open(), Some(root.join("sub/x.nc")));
        b.up();
        assert_eq!(b.dir, root);
        assert_eq!(b.entries[b.selected].name, "sub");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
