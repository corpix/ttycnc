use std::collections::{BTreeMap, VecDeque};

use crate::machine::Snapshot;
use crate::macros::{Reply, Request, Running, Value, Widget, Window};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    #[default]
    Builtin,
    User,
}

impl Group {
    fn contains(self, entry: &crate::macros::catalog::Entry) -> bool {
        matches!(
            (self, &entry.source),
            (Self::Builtin, crate::macros::catalog::Source::Builtin(_))
                | (Self::User, crate::macros::catalog::Source::File(_))
        )
    }
}

#[derive(Default)]
pub(super) struct MacroUi {
    pub running: Option<Running>,
    pub entries: Vec<crate::macros::catalog::Entry>,
    pub selected: usize,
    pub group: Group,
    window: Option<Window>,
    values: BTreeMap<String, Value>,
    pub log: VecDeque<String>,
}

impl MacroUi {
    pub fn select_group(&mut self, group: Group) {
        if self.group != group {
            self.group = group;
            self.selected = 0;
        }
    }

    pub fn entry_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| self.group.contains(e))
            .count()
    }

    fn selected_entry(&self) -> Option<&crate::macros::catalog::Entry> {
        self.entries
            .iter()
            .filter(|e| self.group.contains(e))
            .nth(self.selected)
    }

    pub fn note(&mut self, text: String) {
        log::info!("macro: {text}");
        if self.log.len() == 200 {
            self.log.pop_front();
        }
        self.log.push_back(text);
    }

    pub fn poll(&mut self) {
        let requests: Vec<_> = self
            .running
            .as_ref()
            .map(|r| r.requests.try_iter().take(64).collect())
            .unwrap_or_default();
        for request in requests {
            match request {
                Request::Window(w) => {
                    if self.window.as_ref().is_none_or(|old| old.id != w.id) {
                        self.values = w.values();
                    }
                    self.window = Some(w);
                }
                Request::CloseWindow(id) => {
                    if self.window.as_ref().is_some_and(|w| w.id == id) {
                        self.window = None;
                    }
                }
                Request::Message(text) | Request::Log(text) => self.note(text),
                Request::Finished(result) => {
                    let name = self
                        .running
                        .as_ref()
                        .map(|r| r.name.as_str())
                        .unwrap_or("macro");
                    self.note(match result {
                        Ok(()) => format!("{name}: finished"),
                        Err(e) => format!("{name}: {e}"),
                    });
                    self.running = None;
                    self.window = None;
                }
            }
        }
    }

    pub fn has_window(&self) -> bool {
        self.window.is_some()
    }

    pub fn render(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(w) = &self.window else { return };
        let mut chosen = None;
        egui::Modal::new(egui::Id::unique(("macro", w.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(240.0, 600.0));
            ui.heading(&w.title);
            ui.label(
                egui::RichText::new("Tab: next control   Enter: activate   Esc: stop")
                    .small()
                    .weak(),
            );
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 145.0).max(60.0))
                .show(ui, |ui| {
                    widgets(ui, &w.widgets, &mut 0, &mut self.values, snap);
                    if let Some(progress) = w.progress {
                        ui.add(
                            egui::ProgressBar::new(progress as f32)
                                .show_percentage()
                                .corner_radius(0),
                        );
                    }
                });
            let valid = w.validate_reply(&Reply {
                window: w.id,
                button: w.buttons[0].clone(),
                values: self.values.clone(),
            });
            if let Err(error) = &valid {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.horizontal_wrapped(|ui| {
                for button in &w.buttons {
                    if ui
                        .add_enabled(
                            valid.is_ok(),
                            egui::Button::new(button)
                                .min_size(egui::vec2(64.0, super::style::BUTTON)),
                        )
                        .clicked()
                    {
                        chosen = Some(button.clone());
                    }
                }
            });
        });
        if let Some(button) = chosen
            && let Some(running) = &self.running
        {
            running.reply(Reply {
                window: w.id,
                button,
                values: self.values.clone(),
            });
            if !w.live {
                self.window = None;
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
}

fn readout(source: &str, snap: &Snapshot) -> String {
    match source {
        "state" => snap
            .state()
            .map(|s| format!("{s:?}"))
            .unwrap_or_else(|| "Unknown".into()),
        "pins.probe" => snap
            .status
            .as_ref()
            .map(|s| if s.pins.contains('P') { "On" } else { "Off" }.into())
            .unwrap_or_else(|| "?".into()),
        "feed" => super::style::number(snap.status.as_ref().and_then(|s| s.feed)),
        _ => {
            let pos = if source.starts_with("wpos.") {
                snap.wpos
            } else {
                snap.mpos
            };
            let axis = match source.chars().last() {
                Some('x') => 0,
                Some('y') => 1,
                _ => 2,
            };
            super::style::number(pos.map(|p| p[axis]))
        }
    }
}

fn widgets(
    ui: &mut egui::Ui,
    items: &[Widget],
    cursor: &mut usize,
    values: &mut BTreeMap<String, Value>,
    snap: &Snapshot,
) {
    while let Some(widget) = items.get(*cursor) {
        *cursor += 1;
        match widget {
            Widget::Text(text) => {
                ui.label(text);
            }
            Widget::Number {
                id,
                label,
                min,
                max,
                step,
                unit,
                ..
            } => {
                if let Some(Value::Number(v)) = values.get_mut(id) {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        ui.push_id(id, |ui| {
                            ui.add(
                                egui::DragValue::new(v)
                                    .range(*min..=*max)
                                    .speed(*step)
                                    .suffix(format!(" {unit}")),
                            )
                        });
                    });
                }
            }
            Widget::Choice {
                id, label, items, ..
            } => {
                if let Some(Value::Text(v)) = values.get_mut(id) {
                    ui.label(label);
                    ui.horizontal_wrapped(|ui| {
                        for item in items {
                            if ui
                                .add(
                                    egui::Button::selectable(*v == *item, item)
                                        .min_size(egui::vec2(44.0, 32.0)),
                                )
                                .clicked()
                            {
                                *v = item.clone();
                            }
                        }
                    });
                }
            }
            Widget::Check { id, label, .. } => {
                if let Some(Value::Check(v)) = values.get_mut(id) {
                    ui.checkbox(v, label);
                }
            }
            Widget::Readout { label, source } => {
                ui.label(format!("{label}: {}", readout(source, snap)));
            }
            Widget::Row => {
                ui.horizontal_wrapped(|ui| widgets(ui, items, cursor, values, snap));
            }
            Widget::Column => {
                ui.vertical(|ui| widgets(ui, items, cursor, values, snap));
            }
            Widget::End => return,
        }
    }
}

impl super::app::App {
    pub(super) fn macro_tabs(&mut self, ui: &mut egui::Ui) {
        for (group, label, key) in [
            (Group::Builtin, "Built-in", "b"),
            (Group::User, "User", "u"),
        ] {
            if ui
                .add(
                    egui::Button::new(label)
                        .shortcut_text(key)
                        .selected(self.macros.group == group)
                        .min_size(egui::vec2(74.0, ui.available_height())),
                )
                .clicked()
            {
                self.macros.select_group(group);
            }
        }
    }

    pub(super) fn refresh_macros(&mut self) {
        let dir = self
            .config_path
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("macros");
        self.macros.entries = crate::macros::catalog::builtins();
        match crate::macros::catalog::list(&dir) {
            Ok(entries) => self.macros.entries.extend(entries),
            Err(error) => self.macros.note(error),
        }
        self.macros.selected = self
            .macros
            .selected
            .min(self.macros.entry_count().saturating_sub(1));
    }

    pub(super) fn run_macro(&mut self) {
        if self.macros.running.is_some()
            || self.snap.macro_name.is_some()
            || self.snap.job.is_some()
        {
            return self.notify("a macro or job is already running");
        }
        let Some(entry) = self.macros.selected_entry().cloned() else {
            return;
        };
        if let Some(path) = entry.gcode() {
            self.loaded = None;
            self.load(path.to_owned());
            if self.loaded.as_ref().is_some_and(|l| l.path == path) {
                self.act(super::keys::Action::Start);
            }
            return;
        }
        match entry.script() {
            Ok(source) => {
                let ctx = self.macro_ctx.clone();
                self.macros.note(format!("{}: starting", entry.name));
                self.macros.running = Some(crate::macros::start(
                    entry.name,
                    source,
                    self.handle.remote(),
                    move || ctx.request_repaint(),
                ));
            }
            Err(error) => self.macros.note(format!("{}: {error}", entry.name)),
        }
    }

    pub(super) fn macros_screen(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Refresh (F5)").clicked() {
                self.refresh_macros();
            }
            let can_run = self.macros.running.is_none()
                && self.snap.macro_name.is_none()
                && self.snap.job.is_none()
                && self.snap.state() == Some(&crate::dialect::State::Idle);
            if ui
                .add_enabled(
                    can_run && self.macros.entry_count() > 0,
                    egui::Button::new("Run (Enter)"),
                )
                .clicked()
            {
                self.run_macro();
            }
            if let Some(running) = &self.macros.running {
                ui.label(format!("Running: {}", running.name));
            }
        });
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(165.0);
                egui::ScrollArea::vertical().id_salt("macro-list").show(ui, |ui| {
                    for (i, entry) in self.macros.entries.iter().filter(|e| self.macros.group.contains(e)).enumerate() {
                        let selected = self.macros.selected == i;
                        let r = ui.add(egui::Button::selectable(selected, &entry.name).min_size(egui::vec2(ui.available_width(), 32.0)));
                        if selected { r.scroll_to_me(None); }
                        if r.clicked() { self.macros.selected = i; }
                    }
                    if self.macros.entry_count() == 0 { ui.label("Place .rhai or .nc files in the macros directory beside ttycnc.conf."); }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt("macro-log").stick_to_bottom(true).show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    for line in &self.macros.log { ui.label(line); }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_select_only_their_own_entries() {
        let mut ui = MacroUi {
            entries: crate::macros::catalog::builtins(),
            ..MacroUi::default()
        };
        let builtins = ui.entry_count();
        assert!(builtins > 0);
        ui.entries.push(crate::macros::catalog::Entry {
            name: "custom.rhai".into(),
            source: crate::macros::catalog::Source::File("custom.rhai".into()),
        });
        assert_eq!(ui.entry_count(), builtins);
        assert!(!ui.selected_entry().unwrap().name.contains("(built-in)"));
        ui.select_group(Group::User);
        assert_eq!(ui.entry_count(), 1);
        assert_eq!(ui.selected_entry().unwrap().name, "custom.rhai");
        ui.select_group(Group::Builtin);
        assert!(matches!(
            ui.selected_entry().unwrap().source,
            crate::macros::catalog::Source::Builtin(_)
        ));
    }
}
