use std::time::Instant;

use egui::{RichText, Ui};

use super::app::{App, TouchJog};
use super::keys::Action;
use super::style;

type Cell = Option<(&'static str, usize, f64)>;

const PAD: [[Cell; 3]; 3] = [
    [None, Some(("Y+", 1, 1.0)), Some(("Z+", 2, 1.0))],
    [Some(("X-", 0, -1.0)), None, Some(("X+", 0, 1.0))],
    [None, Some(("Y-", 1, -1.0)), Some(("Z-", 2, -1.0))],
];

impl App {
    pub(super) fn jog_screen(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(186.0);
                self.dro(ui);
                ui.add_space(2.0);
                self.steps(ui);
            });
            ui.separator();
            self.pad(ui);
            ui.separator();
            ui.vertical(|ui| {
                let buttons = [
                    ("Home", "h", Action::Home),
                    ("Unlock", "u", Action::Unlock),
                    ("Zero", "0", Action::ZeroAll),
                    ("Reset", "r", Action::Reset),
                    ("Check", "k", Action::CheckMode),
                ];
                for (label, key, action) in buttons {
                    let button = egui::Button::new(label)
                        .shortcut_text(key)
                        .min_size(egui::vec2(ui.available_width(), 33.0));
                    if ui.add(button).clicked() {
                        self.act(action);
                    }
                }
            });
        });
    }

    fn dro(&mut self, ui: &mut Ui) {
        let w = self.snap.wpos;
        let m = self.snap.mpos;
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .add_sized(
                        [34.0, 34.0],
                        egui::Button::new(RichText::new(*axis).strong()),
                    )
                    .clicked()
                {
                    self.act(Action::Zero(i));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        RichText::new(style::number(w.map(|p| p[i])))
                            .text_style(style::dro())
                            .strong(),
                    );
                    ui.label(
                        RichText::new(format!("M{}", style::number(m.map(|p| p[i]))))
                            .monospace()
                            .small()
                            .weak(),
                    );
                });
            });
        }
    }

    fn steps(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("step 1-9, zero x y z 0").small().weak());
        ui.horizontal_wrapped(|ui| {
            for i in 0..self.config.steps.len() {
                let label = style::step(self.config.steps[i]);
                let button = egui::Button::new(label)
                    .selected(i == self.step)
                    .min_size(egui::vec2(30.0, 30.0));
                if ui.add(button).clicked() {
                    self.act(Action::Step(i));
                }
            }
        });
    }

    fn pad(&mut self, ui: &mut Ui) {
        let mut down = None;
        let mut tapped = None;
        ui.vertical(|ui| {
            for row in PAD {
                ui.horizontal(|ui| {
                    for cell in row {
                        let size = [style::PAD, style::PAD];
                        match cell {
                            Some((label, axis, sign)) => {
                                let r = ui.add_sized(
                                    size,
                                    egui::Button::new(RichText::new(label).heading()),
                                );
                                if r.is_pointer_button_down_on() {
                                    down = Some((axis, sign));
                                } else if r.clicked() {
                                    tapped = Some((axis, sign));
                                }
                            }
                            None if row[0].is_some() => {
                                if ui.add_sized(size, egui::Button::new("Go 0\n g")).clicked() {
                                    self.act(Action::GoToZero);
                                }
                            }
                            None => {
                                ui.add_space(style::PAD + ui.spacing().item_spacing.x);
                            }
                        }
                    }
                });
            }
            ui.label(
                RichText::new("arrows, PgUp/PgDn\nshift: hold to move")
                    .small()
                    .weak(),
            );
        });
        self.touch_jog(down, tapped);
    }

    fn touch_jog(&mut self, down: Option<(usize, f64)>, tapped: Option<(usize, f64)>) {
        let now = Instant::now();
        match (&mut self.touch, down) {
            (None, Some((axis, sign))) => {
                self.touch = Some(TouchJog {
                    axis,
                    sign,
                    since: now,
                    continuous: false,
                });
            }
            (Some(t), Some(_)) => {
                if !t.continuous && t.since.elapsed() >= std::time::Duration::from_millis(400) {
                    t.continuous = true;
                    let (axis, sign) = (t.axis, t.sign);
                    self.act(Action::JogHold { axis, sign });
                }
            }
            (Some(t), None) => {
                let (axis, sign, continuous) = (t.axis, t.sign, t.continuous);
                self.touch = None;
                if continuous {
                    self.act(Action::JogRelease);
                } else {
                    self.act(Action::JogStep { axis, sign });
                }
            }
            (None, None) => {
                if let Some((axis, sign)) = tapped {
                    self.act(Action::JogStep { axis, sign });
                }
            }
        }
    }
}
