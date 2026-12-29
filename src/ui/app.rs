use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Color32, RichText};

use super::files::Browser;
use super::keys::{self, Action, Context, Screen};
use super::style;
use crate::config::Config;
use crate::dialect::{self, Realtime, State};
use crate::gcode::{Program, Rates};
use crate::machine::{Command, Event, Handle, Link, RunView, Snapshot, port};

const HOLD_TO_JOG: Duration = Duration::from_millis(400);
const NOTICE: Duration = Duration::from_secs(6);
const SCAN: Duration = Duration::from_secs(1);

pub struct Loaded {
    pub name: String,
    pub path: PathBuf,
    pub program: Arc<Program>,
    pub rates: Rates,
}

pub enum Dialog {
    Alarm {
        code: u16,
        text: String,
    },
    JobError {
        code: u16,
        text: String,
        source: Option<usize>,
    },
    ConfirmStop,
    ConfirmStart {
        errors: usize,
    },
    StopStalled {
        waited: f64,
    },
}

pub struct TouchJog {
    pub axis: usize,
    pub sign: f64,
    pub since: Instant,
    pub continuous: bool,
}

pub struct DeviceForm {
    pub steps: String,
    pub feed: String,
    pub z_feed: String,
    pub spindle_rpm: String,
    pub message: Option<String>,
}

pub struct App {
    pub(super) macro_ctx: egui::Context,
    pub(super) macros: super::macros::MacroUi,
    pub(super) handle: Handle,
    pub(super) config: Config,
    pub(super) config_path: PathBuf,
    pub(super) screen: Screen,
    pub(super) snap: Snapshot,
    pub(super) browser: Browser,
    pub(super) loaded: Option<Loaded>,
    pub(super) dialog: Option<Dialog>,
    pub(super) notice: Option<(String, Instant)>,
    pub(super) step: usize,
    pub(super) key_jog: bool,
    pub(super) touch: Option<TouchJog>,
    pub(super) ports: Vec<String>,
    pub(super) port: usize,
    pub(super) device: DeviceForm,
    pub(super) scanned: Instant,
    pub(super) job_started: Option<Instant>,
    pub(super) ctx_unfocus: bool,
    pub(super) view_cache: Option<super::view::ViewCache>,
    pub(super) view: super::view::ViewState,
}

impl App {
    pub fn new(ctx: egui::Context, config: Config, config_path: PathBuf) -> Self {
        style::apply(&ctx);
        let handle = {
            let ctx = ctx.clone();
            Handle::spawn(move || ctx.request_repaint())
        };
        let ports = port::candidates();
        let wanted = config.port.clone().or_else(|| match ports.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        });
        if let Some(path) = &wanted {
            handle.send(Command::Connect(path.clone()));
        }
        let port = wanted
            .as_ref()
            .and_then(|w| ports.iter().position(|p| p == w))
            .unwrap_or(0);
        let device = DeviceForm {
            steps: config
                .steps
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .join(", "),
            feed: config.feed.to_string(),
            z_feed: config.z_feed.to_string(),
            spindle_rpm: config.spindle_rpm.to_string(),
            message: None,
        };
        let mut app = Self {
            macro_ctx: ctx,
            macros: super::macros::MacroUi::default(),
            handle,
            browser: Browser::new(config.directory.clone()),
            step: 2.min(config.steps.len() - 1),
            config,
            config_path,
            screen: Screen::Jog,
            snap: Snapshot::default(),
            loaded: None,
            dialog: None,
            notice: None,
            key_jog: false,
            touch: None,
            ports,
            port,
            device,
            scanned: Instant::now(),
            job_started: None,
            ctx_unfocus: false,
            view_cache: None,
            view: super::view::ViewState::default(),
        };
        app.refresh_macros();
        app
    }

    pub(super) fn notify(&mut self, text: impl Into<String>) {
        let text = text.into();
        log::info!("{text}");
        self.notice = Some((text, Instant::now()));
    }

    pub(super) fn send(&self, command: Command) {
        self.handle.send(command);
    }

    pub(super) fn moving(&self) -> bool {
        !self.snap.state().is_some_and(State::is_still)
    }

    fn events(&mut self) {
        let events: Vec<Event> = self.handle.events().collect();
        for event in events {
            match event {
                Event::Connected { dialect, version } => {
                    self.notify(format!("connected: {version} ({dialect})"))
                }
                Event::Disconnected(why) => self.notify(why),
                Event::Alarm { code, text } => self.dialog = Some(Dialog::Alarm { code, text }),
                Event::Error {
                    code,
                    text,
                    source: Some(source),
                } => {
                    self.dialog = Some(Dialog::JobError {
                        code,
                        text,
                        source: Some(source),
                    })
                }
                Event::Error { code, text, .. } => self.notify(format!("error {code}: {text}")),
                Event::Message(text) => self.notify(text),
                Event::JobDone {
                    name,
                    seconds,
                    completed_cut,
                } => {
                    if completed_cut
                        && let Some(loaded) = &self.loaded
                        && loaded.name == name
                    {
                        self.view.finished_program = Some(loaded.program.clone());
                    }
                    self.notify(format!("{name} done in {}", style::time(seconds)))
                }
                Event::JobStopped { name, acked } => {
                    self.notify(format!("{name} stopped after {acked} lines"))
                }
                Event::Rejected(why) => self.notify(why),
                Event::Notice(text) => self.notify(text),
                Event::StopStalled { waited } => self.dialog = Some(Dialog::StopStalled { waited }),
                Event::MacroCancelled(_)
                | Event::LineDone { .. }
                | Event::Probe { .. }
                | Event::StateChanged { .. }
                | Event::PinsChanged { .. } => {}
            }
        }
        if matches!(self.dialog, Some(Dialog::JobError { .. }))
            && self.snap.run != RunView::HeldOnError
        {
            self.dialog = None;
        }
        if matches!(self.dialog, Some(Dialog::StopStalled { .. }))
            && self.snap.run != RunView::Stopping
        {
            self.dialog = None;
        }
        if matches!(self.dialog, Some(Dialog::ConfirmStop))
            && self.snap.run == RunView::Idle
            && !self.moving()
        {
            self.dialog = None;
        }
        if self.snap.job.is_some() {
            self.job_started.get_or_insert_with(Instant::now);
        } else {
            self.job_started = None;
        }
    }

    pub(super) fn load(&mut self, path: PathBuf) {
        let text = match std::fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => return self.notify(format!("{}: {e}", path.display())),
        };
        let dialect =
            dialect::create(&self.snap.dialect).unwrap_or_else(|| Box::new(dialect::Grbl11));
        let rates = self.snap.rates;
        let check = |b: &crate::gcode::Block| dialect.check(b);
        let program = Program::parse(&text, &rates, &check);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.notify(format!(
            "loaded {name}: {} lines, {} issues",
            program.lines.len(),
            program.issues.len()
        ));
        self.loaded = Some(Loaded {
            name,
            path,
            program: Arc::new(program),
            rates,
        });
    }

    fn reload_for_rates(&mut self) {
        let stale = self
            .loaded
            .as_ref()
            .is_some_and(|l| l.rates != self.snap.rates && self.snap.job.is_none());
        if stale && let Some(path) = self.loaded.as_ref().map(|l| l.path.clone()) {
            self.load(path);
        }
    }

    pub(super) fn act(&mut self, action: Action) {
        log::debug!("action {action:?}");
        match action {
            Action::RefreshMacros => self.refresh_macros(),
            Action::BuiltinMacros => self.macros.select_group(super::macros::Group::Builtin),
            Action::UserMacros => self.macros.select_group(super::macros::Group::User),
            Action::Screen(s) => self.screen = s,
            Action::NextScreen => self.screen = self.screen.next(1),
            Action::PrevScreen => self.screen = self.screen.next(-1),
            Action::JogStep { axis, sign } => {
                let mut delta = [0.0; 3];
                delta[axis] = sign * self.config.steps[self.step];
                let feed = self.feed(axis);
                self.send(Command::Jog { delta, feed });
            }
            Action::JogHold { axis, sign } => {
                let mut direction = [0.0; 3];
                direction[axis] = sign;
                let feed = self.feed(axis);
                self.key_jog = true;
                self.send(Command::JogStart { direction, feed });
            }
            Action::JogRelease => {
                if self.key_jog {
                    self.key_jog = false;
                    self.send(Command::JogStop);
                }
            }
            Action::Step(i) => {
                if i < self.config.steps.len() {
                    self.step = i;
                }
            }
            Action::ZeroAll => self.send(Command::SetZero([true; 3])),
            Action::Zero(axis) => {
                let mut axes = [false; 3];
                axes[axis] = true;
                self.send(Command::SetZero(axes));
            }
            Action::GoToZero => self.send(Command::GoToZero {
                feed: self.config.feed,
            }),
            Action::Home => {
                if matches!(self.dialog, Some(Dialog::Alarm { .. })) {
                    self.dialog = None;
                }
                self.send(Command::Home);
            }
            Action::Unlock => {
                if matches!(self.dialog, Some(Dialog::Alarm { .. })) {
                    self.dialog = None;
                }
                self.send(Command::Unlock);
            }
            Action::Reset => {
                if matches!(self.dialog, Some(Dialog::StopStalled { .. })) {
                    self.dialog = None;
                    self.send(Command::ResetNow);
                } else {
                    self.send(Command::Reset);
                }
            }
            Action::CheckMode => self.send(Command::CheckMode),
            Action::HoldResume => {
                let held = matches!(self.snap.run, RunView::Holding | RunView::HeldOnError)
                    || matches!(self.snap.state(), Some(State::Hold(_) | State::Door(_)));
                if held {
                    self.send(Command::Resume);
                } else {
                    self.send(Command::Hold);
                }
            }
            Action::Stop if self.macros.running.is_some() => {
                self.macros.running.as_ref().unwrap().abort();
            }
            Action::Stop => {
                if self.snap.run != RunView::Idle {
                    if self.snap.run != RunView::Stopping {
                        self.dialog = Some(Dialog::ConfirmStop);
                    }
                } else if self.moving() {
                    self.send(Command::Stop);
                }
            }
            Action::Start => {
                let Some(loaded) = &self.loaded else {
                    return self.notify("load a file first");
                };
                if let Some(issue) = loaded.program.blocking_issue() {
                    return self.notify(issue.to_string());
                }
                let errors = loaded.program.errors();
                if errors > 0 {
                    self.dialog = Some(Dialog::ConfirmStart { errors });
                } else {
                    self.start();
                }
            }
            Action::Override(r) => self.send(Command::Override(r)),
            Action::ToggleSpindle => self.send(Command::ToggleSpindle {
                rpm: self.spindle_rpm(),
            }),
            Action::OverridesReset => {
                for r in [
                    Realtime::FeedReset,
                    Realtime::SpindleReset,
                    Realtime::RapidReset,
                ] {
                    self.send(Command::Override(r));
                }
            }
            Action::Up => self.list_move(-1),
            Action::Down => self.list_move(1),
            Action::PageUp => self.list_move(-6),
            Action::PageDown => self.list_move(6),
            Action::Enter if self.screen == Screen::Macros => self.run_macro(),
            Action::Enter => {
                if let Some(path) = self.browser.open() {
                    self.load(path);
                }
            }
            Action::Back => self.browser.up(),
            Action::Connect => {
                if let Some(path) = self.ports.get(self.port).cloned() {
                    self.config.port = Some(path.clone());
                    self.save_config();
                    self.send(Command::Connect(path));
                }
            }
            Action::Disconnect => self.send(Command::Disconnect),
            Action::ZoomIn => self.view.zoom_by(2.0),
            Action::ZoomOut => self.view.zoom_by(0.5),
            Action::ZoomFit => self.view.fit(),
            Action::Projection(p) => self.view.set_projection(p),
            Action::NextProjection => self.view.set_projection(self.view.projection.next()),
            Action::Pan { right, up } => self.view.pan(right as f32, up as f32),
            Action::CenterOnTool => self.view.center_on_tool(),
            Action::Confirm => match self.dialog.take() {
                Some(Dialog::ConfirmStop) => self.send(Command::Stop),
                Some(Dialog::ConfirmStart { .. }) => self.start(),
                Some(Dialog::JobError { .. }) => self.send(Command::Resume),
                Some(Dialog::Alarm { .. } | Dialog::StopStalled { .. }) | None => {}
            },
            Action::Cancel => match self.dialog.take() {
                Some(Dialog::JobError { .. }) => self.send(Command::Stop),
                Some(_) => {}
                None => {
                    self.ctx_unfocus = true;
                }
            },
        }
    }

    fn scan(&mut self) {
        if self.scanned.elapsed() < SCAN {
            return;
        }
        self.scanned = Instant::now();
        let selected = self.ports.get(self.port).cloned();
        let ports = port::candidates();
        if ports != self.ports {
            self.port = selected
                .and_then(|s| ports.iter().position(|p| *p == s))
                .unwrap_or(0);
            self.ports = ports;
        }
    }

    fn start(&mut self) {
        if let Some(loaded) = &self.loaded {
            self.view.finished_program = None;
            self.send(Command::Start {
                name: loaded.name.clone(),
                program: loaded.program.clone(),
            });
            self.screen = Screen::Run;
        }
    }

    fn feed(&self, axis: usize) -> f64 {
        if axis == 2 {
            self.config.z_feed
        } else {
            self.config.feed
        }
    }

    fn list_move(&mut self, delta: isize) {
        match self.screen {
            Screen::Files => self.browser.move_by(delta),
            Screen::Macros => {
                let last = self.macros.entry_count().saturating_sub(1) as isize;
                self.macros.selected =
                    (self.macros.selected as isize + delta).clamp(0, last) as usize;
            }
            Screen::Device if !self.ports.is_empty() => {
                let last = self.ports.len() as isize - 1;
                self.port = (self.port as isize + delta).clamp(0, last) as usize;
            }
            _ => {}
        }
    }

    pub(super) fn spindle_rpm(&self) -> f64 {
        self.snap
            .spindle_max
            .map_or(self.config.spindle_rpm, |max| {
                self.config.spindle_rpm.min(max)
            })
    }

    pub(super) fn save_config(&mut self) {
        self.config.directory = self.browser.dir.clone();
        if let Err(e) = self.config.save(&self.config_path) {
            self.notify(format!("cannot save settings: {e}"));
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if self.macros.running.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.act(Action::Stop);
            return;
        }
        if self.macros.has_window() {
            return;
        }
        let editing = ctx.text_edit_focused();
        let context = if self.dialog.is_some() {
            Context::Dialog
        } else if editing {
            Context::Editing
        } else {
            Context::Screen(self.screen)
        };
        let (events, focused) = ctx.input(|i| (i.events.clone(), i.focused));
        let mut actions = Vec::new();
        for event in &events {
            if let egui::Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } = event
                && let Some(action) = keys::map(context, *key, *modifiers, *pressed, *repeat)
            {
                actions.push(action);
            }
        }
        if !editing {
            ctx.input_mut(|i| {
                i.events.retain(|e| !matches!(e, egui::Event::Key { .. }));
            });
        } else {
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::Tab,
                            ..
                        }
                    )
                });
            });
        }
        if !focused && self.key_jog {
            actions.push(Action::JogRelease);
        }
        for action in actions {
            self.act(action);
        }
    }
}

impl super::gl::App for App {
    fn update(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.snap = self.handle.snapshot();
        self.events();
        self.macros.poll();
        self.reload_for_rates();
        if self.ctx_unfocus {
            self.ctx_unfocus = false;
            ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap_or(egui::Id::NULL)));
        }
        self.keyboard(&ctx);
        if !ctx.text_edit_focused() && !self.macros.has_window() {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        if self.screen == Screen::Device {
            self.scan();
            ctx.request_repaint_after(SCAN);
        }

        let status_frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin {
            left: 0,
            right: 8,
            top: 0,
            bottom: 0,
        });
        egui::Panel::top("status")
            .exact_size(28.0)
            .frame(status_frame)
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::bottom("tabs")
            .exact_size(44.0)
            .show(ui, |ui| self.tab_bar(ui));
        egui::CentralPanel::default().show(ui, |ui| match self.screen {
            Screen::Jog => self.jog_screen(ui),
            Screen::Files => self.files_screen(ui),
            Screen::Macros => self.macros_screen(ui),
            Screen::Run => self.run_screen(ui),
            Screen::View => self.view_screen(ui),
            Screen::Device => self.device_screen(ui),
        });
        self.macros.render(&ctx, &self.snap);
        self.dialogs(&ctx);

        if let Some((_, at)) = &self.notice {
            let left = NOTICE.saturating_sub(at.elapsed());
            if left.is_zero() {
                self.notice = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }
        if let Some(t) = &self.touch
            && !t.continuous
        {
            ctx.request_repaint_after(HOLD_TO_JOG.saturating_sub(t.since.elapsed()));
        }
        if self.macros.running.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.snap.job.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}

impl App {
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            let (text, color) = style::state_label(&self.snap);
            ui.add(
                egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
                    .fill(color)
                    .min_size(egui::vec2(80.0, ui.available_height()))
                    .stroke(egui::Stroke::NONE)
                    .sense(egui::Sense::hover()),
            );
            if self.screen == Screen::Macros {
                self.macro_tabs(ui);
            }
            let file = self
                .loaded
                .as_ref()
                .filter(|_| self.screen == Screen::View)
                .map(|l| l.name.clone());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(file) = file {
                    ui.label(RichText::new(file).strong());
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let text = if let Some((text, _)) = &self.notice {
                        RichText::new(text).color(Color32::from_rgb(255, 213, 79))
                    } else if let Some(error) = &self.snap.validation_error {
                        RichText::new(error).color(Color32::LIGHT_RED)
                    } else {
                        let port = if self.snap.port.is_empty() {
                            "no port".to_string()
                        } else {
                            self.snap.port.clone()
                        };
                        let text = if self.snap.link == Link::Ready {
                            format!("{}  {}", port, self.snap.version)
                        } else {
                            port
                        };
                        RichText::new(text).weak()
                    };
                    ui.add(egui::Label::new(text).truncate());
                });
            });
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            for screen in Screen::ALL {
                let selected = self.screen == screen;
                if ui
                    .add(
                        egui::Button::new(screen.title())
                            .selected(selected)
                            .min_size(egui::vec2(44.0, style::BUTTON - 4.0)),
                    )
                    .clicked()
                {
                    self.act(Action::Screen(screen));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let stop = egui::Button::new(RichText::new("Stop").strong().color(Color32::WHITE))
                    .fill(Color32::from_rgb(183, 28, 28))
                    .min_size(egui::vec2(52.0, style::BUTTON - 4.0));
                if ui.add(stop).clicked() {
                    self.act(Action::Stop);
                }
                let held = matches!(self.snap.run, RunView::Holding | RunView::HeldOnError)
                    || matches!(self.snap.state(), Some(State::Hold(_)));
                let label = if held { "Resume" } else { "Hold" };
                if ui
                    .add(egui::Button::new(label).min_size(egui::vec2(64.0, style::BUTTON - 4.0)))
                    .clicked()
                {
                    self.act(Action::HoldResume);
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let (title, body, buttons): (String, String, Vec<(&str, Action)>) = match dialog {
            Dialog::Alarm { code, text } => (
                format!("Alarm {code}"),
                text.clone(),
                vec![
                    ("Unlock (u)", Action::Unlock),
                    ("Home (h)", Action::Home),
                    ("Close (Enter)", Action::Confirm),
                ],
            ),
            Dialog::JobError { code, text, source } => (
                format!("Error {code}"),
                format!(
                    "{text}\non line {}. The job is on hold.",
                    source.map(|s| s.to_string()).unwrap_or_else(|| "?".into())
                ),
                vec![
                    ("Resume (Enter)", Action::Confirm),
                    ("Stop (Esc)", Action::Cancel),
                ],
            ),
            Dialog::ConfirmStop => (
                "Stop the job?".into(),
                "Feed hold, then reset once the machine stands still.".into(),
                vec![
                    ("Stop (Enter)", Action::Confirm),
                    ("Go on (Esc)", Action::Cancel),
                ],
            ),
            Dialog::StopStalled { waited } => {
                let (state, _) = style::state_label(&self.snap);
                let m = self.snap.mpos;
                let feed = self
                    .snap
                    .status
                    .as_ref()
                    .and_then(|s| s.feed)
                    .unwrap_or(0.0);
                (
                    "Machine still moving?".into(),
                    format!(
                        "Feed hold was sent {waited:.0} s ago, but the controller still reports \
                         {state} at X{} Y{} Z{}, feed {feed:.0}.\n\
                         Reset now ends the job at once. If the machine is really moving, \
                         the position is lost and it must be homed again. \
                         Wait gives it more time.",
                        style::number(m.map(|p| p[0])).trim(),
                        style::number(m.map(|p| p[1])).trim(),
                        style::number(m.map(|p| p[2])).trim(),
                    ),
                    vec![
                        ("Wait (Enter)", Action::Confirm),
                        ("Reset now (r)", Action::Reset),
                    ],
                )
            }
            Dialog::ConfirmStart { errors } => (
                "Start anyway?".into(),
                format!("The file has {errors} lines the controller will reject."),
                vec![
                    ("Start (Enter)", Action::Confirm),
                    ("Cancel (Esc)", Action::Cancel),
                ],
            ),
        };
        let mut chosen = None;
        egui::Modal::new(egui::Id::unique("dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(title);
            ui.label(body);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (label, action) in buttons {
                    if ui
                        .add(egui::Button::new(label).min_size(egui::vec2(110.0, style::BUTTON)))
                        .clicked()
                    {
                        chosen = Some(action);
                    }
                }
            });
        });
        if let Some(action) = chosen {
            self.act(action);
        }
    }
}
