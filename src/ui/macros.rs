use std::collections::{BTreeMap, VecDeque};

use crate::machine::Snapshot;
use crate::macros::{Reply, Request, Running, Value, Widget, Window};

#[derive(Default)]
pub(super) struct MacroUi {
    pub running: Option<Running>,
    window: Option<Window>,
    values: BTreeMap<String, Value>,
    pub log: VecDeque<String>,
}

impl MacroUi {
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
            .map(|r| r.requests.try_iter().collect())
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
