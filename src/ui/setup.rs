use egui::{RichText, Ui};

use super::app::App;
use super::keys::Action;
use crate::config::parse_steps;
use crate::machine::Link;

impl App {
    pub(super) fn setup_screen(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(220.0);
                ui.label(RichText::new("Port").strong());
                egui::ScrollArea::vertical()
                    .max_height(96.0)
                    .id_salt("ports")
                    .show(ui, |ui| {
                        if self.ports.is_empty() {
                            ui.label(RichText::new("no /dev/ttyUSB* or /dev/ttyACM*").weak());
                        }
                        for i in 0..self.ports.len() {
                            let selected = i == self.port;
                            let text = self.ports[i].clone();
                            if ui.selectable_label(selected, text).clicked() {
                                self.port = i;
                            }
                        }
                    });
                ui.horizontal(|ui| {
                    let size = egui::vec2(70.0, 34.0);
                    if ui
                        .add(egui::Button::new("Connect").min_size(size))
                        .clicked()
                    {
                        self.act(Action::Connect);
                    }
                    if ui
                        .add(egui::Button::new("Close  d").min_size(size))
                        .clicked()
                    {
                        self.act(Action::Disconnect);
                    }
                    if ui
                        .add(egui::Button::new("Scan  r").min_size(size))
                        .clicked()
                    {
                        self.act(Action::Rescan);
                    }
                });
                let link = match self.snap.link {
                    Link::Ready => format!("{} on {}", self.snap.version, self.snap.port),
                    Link::Offline => "not connected".into(),
                    _ => format!("connecting to {}", self.snap.port),
                };
                ui.label(RichText::new(link).small());
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.label(RichText::new("Jog").strong());
                egui::Grid::new("jog settings")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("steps mm");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.setup.steps).desired_width(140.0),
                        );
                        ui.end_row();
                        ui.label("feed XY");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.setup.feed).desired_width(140.0),
                        );
                        ui.end_row();
                        ui.label("feed Z");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.setup.z_feed).desired_width(140.0),
                        );
                        ui.end_row();
                    });
                if ui
                    .add(egui::Button::new("Save").min_size(egui::vec2(80.0, 34.0)))
                    .clicked()
                {
                    self.apply_setup();
                }
                if let Some(message) = &self.setup.message {
                    ui.label(RichText::new(message).small());
                }
            });
        });
    }

    fn apply_setup(&mut self) {
        let feed = |s: &str| s.trim().parse::<f64>().ok().filter(|v| *v > 0.0);
        let result = parse_steps(&self.setup.steps).and_then(|steps| {
            let f = feed(&self.setup.feed).ok_or("feed XY must be a positive number")?;
            let z = feed(&self.setup.z_feed).ok_or("feed Z must be a positive number")?;
            Ok((steps, f, z))
        });
        match result {
            Ok((steps, feed, z_feed)) => {
                self.config.steps = steps;
                self.config.feed = feed;
                self.config.z_feed = z_feed;
                self.step = self.step.min(self.config.steps.len() - 1);
                self.save_config();
                self.setup.message = Some(format!("saved to {}", self.config_path.display()));
            }
            Err(e) => self.setup.message = Some(e),
        }
    }
}
