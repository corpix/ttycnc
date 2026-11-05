use egui::{RichText, Ui};

use super::app::App;
use super::keys::Action;
use super::style;
use crate::dialect::{Realtime, SpindleState};
use crate::machine::RunView;

impl App {
    pub(super) fn run_screen(&mut self, ui: &mut Ui) {
        let name = self
            .snap
            .job
            .as_ref()
            .map(|j| j.name.clone())
            .or_else(|| self.loaded.as_ref().map(|l| l.name.clone()))
            .unwrap_or_else(|| "no file loaded".into());
        let (fraction, text, left, total) = match &self.snap.job {
            Some(job) => (
                job.acked as f32 / job.total.max(1) as f32,
                format!("line {} of {}", job.source, job.source_lines),
                job.seconds_left,
                job.seconds_total,
            ),
            None => {
                let total = self
                    .loaded
                    .as_ref()
                    .map(|l| l.program.seconds)
                    .unwrap_or(0.0);
                (0.0, "ready".into(), total, total)
            }
        };
        let elapsed = self
            .job_started
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).strong());
            ui.label(format!(
                "{} elapsed, ~{} left of {}",
                style::time(elapsed),
                style::time(left),
                style::time(total)
            ));
        });
        if let Some(job) = &self.snap.job
            && job.errors > 0
        {
            ui.label(
                RichText::new(format!("{} lines rejected", job.errors))
                    .color(egui::Color32::LIGHT_RED),
            );
        }
        ui.add(
            egui::ProgressBar::new(fraction)
                .corner_radius(0)
                .text(text)
                .desired_height(20.0),
        );

        let w = self.snap.wpos;
        ui.label(
            RichText::new(format!(
                "X{} Y{} Z{}",
                style::number(w.map(|p| p[0])),
                style::number(w.map(|p| p[1])),
                style::number(w.map(|p| p[2]))
            ))
            .text_style(style::dro()),
        );

        let spindle = self
            .snap
            .status
            .as_ref()
            .and_then(|s| s.spindle_state.clone());
        let toggle = match spindle {
            Some(SpindleState::Off) => format!("S{:.0} Off", self.spindle_rpm()),
            Some(SpindleState::Clockwise) => "Spindle CW".into(),
            Some(SpindleState::Counterclockwise) => "Spindle CCW".into(),
            None => "Spindle ?".into(),
        };
        ui.horizontal(|ui| {
            let size = egui::vec2(90.0, style::BUTTON);
            let idle = self.snap.run == RunView::Idle;
            let start = egui::Button::new("Start")
                .shortcut_text("Enter")
                .min_size(size);
            if ui.add_enabled(idle, start).clicked() {
                self.act(Action::Start);
            }
            let held = matches!(self.snap.run, RunView::Holding | RunView::HeldOnError);
            let label = if held { "Resume" } else { "Hold" };
            let hold = egui::Button::new(label)
                .shortcut_text("Space")
                .min_size(size);
            if ui.add(hold).clicked() {
                self.act(Action::HoldResume);
            }
            let stop = egui::Button::new("Stop")
                .shortcut_text("Esc")
                .min_size(size);
            if ui.add_enabled(!idle, stop).clicked() {
                self.act(Action::Stop);
            }
            let button = egui::Button::new(toggle)
                .selected(matches!(
                    spindle,
                    Some(SpindleState::Clockwise | SpindleState::Counterclockwise)
                ))
                .shortcut_text("p")
                .min_size(egui::vec2(145.0, style::BUTTON));
            if ui
                .add_enabled(
                    idle && self.snap.macro_name.is_none() && spindle.is_some(),
                    button,
                )
                .on_hover_text("Start the spindle at the speed set on Device, or stop it")
                .clicked()
            {
                self.act(Action::ToggleSpindle);
            }
        });

        let ov = self.snap.overrides;
        let size = egui::vec2(34.0, 30.0);
        ui.horizontal(|ui| {
            ui.label(format!("Feed {}%", ov.feed));
            for (label, r) in [
                ("[ -", Realtime::FeedMinus10),
                ("] +", Realtime::FeedPlus10),
            ] {
                if ui.add(egui::Button::new(label).min_size(size)).clicked() {
                    self.act(Action::Override(r));
                }
            }
            ui.label(format!("Spindle {}%", ov.spindle));
            for (label, r) in [
                ("; -", Realtime::SpindleMinus10),
                ("' +", Realtime::SpindlePlus10),
            ] {
                if ui.add(egui::Button::new(label).min_size(size)).clicked() {
                    self.act(Action::Override(r));
                }
            }
            let rapid = egui::Button::new(format!("Rapid {}%", ov.rapid)).min_size(size);
            if ui.add(rapid).clicked() {
                let next = match ov.rapid {
                    100 => Realtime::Rapid50,
                    50 => Realtime::Rapid25,
                    _ => Realtime::RapidReset,
                };
                self.act(Action::Override(next));
            }
        });
    }
}
