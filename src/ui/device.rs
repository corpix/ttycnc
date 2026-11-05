use egui::{RichText, Ui};

use super::app::App;
use super::keys::Action;
use crate::config::parse_steps;
use crate::dialect::State;
use crate::machine::Link;

impl App {
    pub(super) fn device_screen(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(230.0);
                egui::ScrollArea::vertical()
                    .max_height(62.0)
                    .id_salt("ports")
                    .show(ui, |ui| {
                        for i in 0..self.ports.len() {
                            let selected = i == self.port;
                            let text = self.ports[i].clone();
                            if ui.selectable_label(selected, text).clicked() {
                                self.port = i;
                            }
                        }
                    });
                ui.horizontal(|ui| {
                    let size = egui::vec2(80.0, 32.0);
                    let connect = egui::Button::new("Connect")
                        .shortcut_text("Enter")
                        .min_size(size);
                    if ui.add(connect).clicked() {
                        self.act(Action::Connect);
                    }
                    let close = egui::Button::new("Close").shortcut_text("d").min_size(size);
                    if ui.add(close).clicked() {
                        self.act(Action::Disconnect);
                    }
                });
                let phase = match self.snap.link {
                    Link::Ready => format!("{} on {}", self.snap.version, self.snap.port),
                    Link::Offline => "not connected".into(),
                    _ if matches!(self.snap.state(), Some(State::Home)) => format!(
                        "{}: controller is homing; settings are read when it finishes",
                        self.snap.port
                    ),
                    Link::Opening => format!("{}: waiting for Grbl to start", self.snap.port),
                    Link::Syncing => format!("{}: reading settings", self.snap.port),
                };
                ui.label(RichText::new(phase).small());
                if let Some(error) = &self.snap.validation_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
                egui::ScrollArea::vertical()
                    .id_salt("traffic")
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for line in &self.snap.traffic {
                            ui.label(RichText::new(line).monospace().small().weak());
                        }
                    });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.label(RichText::new("Jog and spindle").strong());
                egui::Grid::new("jog settings")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("steps mm");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.device.steps).desired_width(140.0),
                        );
                        ui.end_row();
                        ui.label("feed XY");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.device.feed).desired_width(140.0),
                        );
                        ui.end_row();
                        ui.label("feed Z");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.device.z_feed)
                                .desired_width(140.0),
                        );
                        ui.end_row();
                        ui.label("spindle rpm");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.device.spindle_rpm)
                                .desired_width(140.0),
                        );
                        ui.end_row();
                    });
                if ui
                    .add(egui::Button::new("Save").min_size(egui::vec2(80.0, 34.0)))
                    .clicked()
                {
                    self.apply_device();
                }
                if let Some(message) = &self.device.message {
                    ui.label(RichText::new(message).small());
                }
            });
        });
    }

    fn apply_device(&mut self) {
        let feed = |s: &str| s.trim().parse::<f64>().ok().filter(|v| *v > 0.0);
        let result = parse_steps(&self.device.steps).and_then(|steps| {
            let f = feed(&self.device.feed).ok_or("feed XY must be a positive number")?;
            let z = feed(&self.device.z_feed).ok_or("feed Z must be a positive number")?;
            let rpm =
                feed(&self.device.spindle_rpm).ok_or("spindle rpm must be a positive number")?;
            Ok((steps, f, z, rpm))
        });
        match result {
            Ok((steps, feed, z_feed, spindle_rpm)) => {
                self.config.steps = steps;
                self.config.feed = feed;
                self.config.z_feed = z_feed;
                self.config.spindle_rpm = spindle_rpm;
                self.step = self.step.min(self.config.steps.len() - 1);
                self.save_config();
                self.device.message = Some(format!("saved to {}", self.config_path.display()));
            }
            Err(e) => self.device.message = Some(e),
        }
    }
}
