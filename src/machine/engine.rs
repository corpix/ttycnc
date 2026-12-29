use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::port::{self, Device, Port};
use super::queue::Queue;
use super::run::{HoldReason, Job, Run, StopPhase};
use crate::dialect::{
    self, Detected, Dialect, Message, Overrides, Realtime, SpindleState, State, Status,
};
use crate::gcode::{Program, Rates};

const POLL: Duration = Duration::from_millis(200);
const BANNER_WAIT: Duration = Duration::from_millis(2500);
const STATUS_LOST: Duration = Duration::from_secs(2);
const BANNER_LOST: Duration = Duration::from_secs(5);
const RECONNECT: Duration = Duration::from_secs(2);
const TRAFFIC: usize = 10;
const STALL_FIRST: Duration = Duration::from_secs(3);
const STALL_AGAIN: Duration = Duration::from_secs(10);
const JOG_SLICE: f64 = 0.15;
const JOG_AHEAD: f64 = 3.0;

#[derive(Debug)]
pub enum Command {
    Connect(String),
    Subscribe(Sender<Event>),
    BeginMacro {
        id: u64,
        name: String,
        reply: Sender<bool>,
    },
    MacroSend {
        owner: u64,
        id: u64,
        line: String,
    },
    EndMacro {
        id: u64,
        stop: bool,
    },
    Send {
        id: u64,
        line: String,
    },
    Attach {
        name: String,
        device: Device,
    },
    Disconnect,
    Jog {
        delta: [f64; 3],
        feed: f64,
    },
    JogStart {
        direction: [f64; 3],
        feed: f64,
    },
    JogStop,
    GoToZero {
        feed: f64,
    },
    SetZero([bool; 3]),
    Home,
    Unlock,
    Reset,
    CheckMode,
    ToggleSpindle {
        rpm: f64,
    },
    Start {
        name: String,
        program: Arc<Program>,
    },
    Hold,
    Resume,
    Stop,
    ResetNow,
    Override(Realtime),
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connected {
        dialect: String,
        version: String,
    },
    Disconnected(String),
    Alarm {
        code: u16,
        text: String,
    },
    Error {
        code: u16,
        text: String,
        source: Option<usize>,
    },
    Message(String),
    MacroCancelled(u64),
    StateChanged {
        before: Option<State>,
        after: State,
    },
    PinsChanged {
        before: String,
        after: String,
    },
    JobDone {
        name: String,
        seconds: f64,
        completed_cut: bool,
    },
    JobStopped {
        name: String,
        acked: usize,
    },
    Rejected(String),
    Notice(String),
    StopStalled {
        waited: f64,
    },
    LineDone {
        id: u64,
        error: Option<String>,
    },
    Probe {
        mpos: [f64; 3],
        hit: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Offline,
    Opening,
    Syncing,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunView {
    #[default]
    Idle,
    Running,
    Holding,
    HeldOnError,
    Stopping,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobView {
    pub name: String,
    pub total: usize,
    pub sent: usize,
    pub acked: usize,
    pub executing: Option<usize>,
    pub source: usize,
    pub source_lines: usize,
    pub seconds_left: f64,
    pub seconds_total: f64,
    pub errors: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub port: String,
    pub link: Link,
    pub dialect: String,
    pub version: String,
    pub status: Option<Status>,
    pub mpos: Option<[f64; 3]>,
    pub wpos: Option<[f64; 3]>,
    pub wco: Option<[f64; 3]>,
    pub overrides: Overrides,
    pub run: RunView,
    pub job: Option<JobView>,
    pub validation_error: Option<String>,
    pub status_sequence: u64,
    pub macro_name: Option<String>,
    pub jogging: bool,
    pub in_flight: usize,
    pub settings: BTreeMap<u16, String>,
    pub rates: Rates,
    pub spindle_max: Option<f64>,
    pub traffic: Vec<String>,
}

impl Snapshot {
    pub fn state(&self) -> Option<&State> {
        self.status.as_ref().map(|s| &s.state)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Job(usize),
    Line(u64),
    Jog,
    Settings,
    ParserState,
    System,
}

struct Continuous {
    direction: [f64; 3],
    feed: f64,
    started: Instant,
    sent: usize,
    releasing: bool,
}

struct Conn {
    path: String,
    port: Box<dyn Port>,
    link: Link,
    opened: Instant,
    queue: Queue<Tag>,
    outbox: VecDeque<(String, Tag)>,
    partial: Vec<u8>,
    last_poll: Instant,
    last_status: Instant,
    version: String,
    traffic: VecDeque<String>,
}

impl Conn {
    fn note(&mut self, line: String) {
        if self.traffic.len() == TRAFFIC {
            self.traffic.pop_front();
        }
        self.traffic.push_back(line);
    }
}

pub struct Handle {
    tx: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub fn spawn(notify: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (etx, events) = mpsc::channel();
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let engine = Engine {
            rx,
            events: etx,
            listeners: RefCell::new(Vec::new()),
            shared: snapshot.clone(),
            notify: Box::new(notify),
            published: Snapshot::default(),
            conn: None,
            dialect: None,
            want: None,
            last_attempt: None,
            run: Run::Idle,
            status: None,
            wco: None,
            overrides: Overrides::default(),
            settings: BTreeMap::new(),
            jog: None,
            stall: None,
            macro_owner: None,
            status_sequence: 0,
            parser_state: None,
            validator: crate::validation::Validator::default(),
            controller_error: Some("controller configuration has not been validated".into()),
        };
        let thread = std::thread::Builder::new()
            .name("machine".into())
            .spawn(move || engine.run())
            .expect("spawn machine thread");
        Self {
            tx,
            snapshot,
            events,
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.lock().unwrap().clone()
    }

    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.events.try_iter()
    }

    pub fn remote(&self) -> Remote {
        Remote {
            tx: self.tx.clone(),
            snapshot: self.snapshot.clone(),
        }
    }
}

#[derive(Clone)]
pub struct Remote {
    tx: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
}

impl Remote {
    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.lock().unwrap().clone()
    }

    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        self.send(Command::Subscribe(tx));
        rx
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Engine {
    rx: Receiver<Command>,
    events: Sender<Event>,
    listeners: RefCell<Vec<Sender<Event>>>,
    shared: Arc<Mutex<Snapshot>>,
    notify: Box<dyn Fn() + Send>,
    published: Snapshot,
    conn: Option<Conn>,
    dialect: Option<Box<dyn Dialect>>,
    want: Option<String>,
    last_attempt: Option<Instant>,
    run: Run,
    status: Option<Status>,
    wco: Option<[f64; 3]>,
    overrides: Overrides,
    settings: BTreeMap<u16, String>,
    jog: Option<Continuous>,
    stall: Option<Instant>,
    macro_owner: Option<(u64, String)>,
    status_sequence: u64,
    parser_state: Option<String>,
    validator: crate::validation::Validator,
    controller_error: Option<String>,
}

impl Engine {
    fn run(mut self) {
        loop {
            let command = if self.conn.is_some() {
                match self.rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            } else {
                match self.rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            };
            if let Some(command) = command {
                if matches!(command, Command::Quit) {
                    return;
                }
                self.command(command);
            }
            if self.conn.is_none() {
                self.reconnect();
            }
            if let Err(err) = self.service() {
                self.lost(format!("port error: {err}"));
            }
            self.publish();
        }
    }

    fn emit(&self, event: Event) {
        log::debug!("event {event:?}");
        self.listeners
            .borrow_mut()
            .retain(|l| l.send(event.clone()).is_ok());
        let _ = self.events.send(event);
        (self.notify)();
    }

    fn reject(&self, why: &str) {
        self.emit(Event::Rejected(why.to_string()));
    }

    fn dialect(&self) -> Option<&dyn Dialect> {
        self.dialect.as_deref()
    }

    fn ready(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| c.link == Link::Ready)
    }

    fn state(&self) -> Option<&State> {
        self.status.as_ref().map(|s| &s.state)
    }

    fn validation_error(&self) -> Option<String> {
        self.controller_error.clone()
    }

    fn validate_controller(&mut self) {
        self.controller_error = self
            .validator
            .check(crate::validation::Input::Controller {
                settings: &self.settings,
                parser_state: self.parser_state.as_deref(),
            })
            .into_iter()
            .find(|finding| finding.blocking)
            .map(|finding| finding.message);
    }

    fn can_move(&self) -> bool {
        self.ready() && self.run.is_idle() && matches!(self.state(), Some(State::Idle | State::Jog))
    }

    fn connect(&mut self, path: &str) {
        self.last_attempt = Some(Instant::now());
        match port::open(path) {
            Ok(port) => {
                self.attach(path, port);
                let others = port::holders(path);
                if !others.is_empty() {
                    let warning = format!(
                        "{path} is also open in {}; it may take the replies",
                        others.join(", ")
                    );
                    if let Some(conn) = self.conn.as_mut() {
                        conn.note(format!("! {warning}"));
                    }
                    self.emit(Event::Notice(warning));
                }
            }
            Err(err) => {
                log::warn!("open {path}: {err}");
            }
        }
    }

    fn attach(&mut self, path: &str, port: Box<dyn Port>) {
        self.parser_state = None;
        self.settings.clear();
        self.wco = None;
        self.validate_controller();
        log::info!("opened {path}");
        let now = Instant::now();
        self.conn = Some(Conn {
            path: path.to_string(),
            port,
            link: Link::Opening,
            opened: now,
            queue: Queue::new(127),
            outbox: VecDeque::new(),
            partial: Vec::new(),
            last_poll: now,
            last_status: now,
            version: String::new(),
            traffic: VecDeque::new(),
        });
    }

    fn reconnect(&mut self) {
        let Some(path) = self.want.clone() else {
            return;
        };
        if self.last_attempt.is_some_and(|t| t.elapsed() < RECONNECT) {
            return;
        }
        self.connect(&path);
    }

    fn lost(&mut self, why: String) {
        self.cancel_macro();
        self.drop_lines(true, "the connection was lost");
        if self.conn.take().is_none() {
            return;
        }
        log::warn!("{why}");
        self.dialect = None;
        self.status = None;
        self.jog = None;
        if let Some(job) = self.run.finish() {
            self.emit(Event::JobStopped {
                name: job.name,
                acked: job.acked,
            });
        }
        self.emit(Event::Disconnected(why));
    }

    fn command(&mut self, command: Command) {
        log::debug!("command {command:?}");
        if self.ready()
            && let Some(error) = self.validation_error()
            && matches!(
                command,
                Command::Start { .. }
                    | Command::Send { .. }
                    | Command::MacroSend { .. }
                    | Command::BeginMacro { .. }
                    | Command::Jog { .. }
                    | Command::JogStart { .. }
                    | Command::GoToZero { .. }
                    | Command::SetZero(_)
                    | Command::Home
                    | Command::CheckMode
                    | Command::ToggleSpindle { .. }
                    | Command::Resume
            )
        {
            match command {
                Command::Send { id, .. } | Command::MacroSend { id, .. } => {
                    self.emit(Event::LineDone {
                        id,
                        error: Some(error),
                    })
                }
                Command::BeginMacro { reply, .. } => {
                    let _ = reply.send(false);
                    self.reject(&error);
                }
                _ => self.reject(&error),
            }
            return;
        }
        if self.macro_owner.is_some()
            && matches!(
                command,
                Command::Start { .. }
                    | Command::Send { .. }
                    | Command::Jog { .. }
                    | Command::JogStart { .. }
                    | Command::GoToZero { .. }
                    | Command::SetZero(_)
                    | Command::Home
                    | Command::Unlock
                    | Command::CheckMode
                    | Command::ToggleSpindle { .. }
            )
        {
            if let Command::Send { id, .. } = command {
                self.emit(Event::LineDone {
                    id,
                    error: Some("a macro is running".into()),
                });
            } else {
                self.reject("a macro is running");
            }
            return;
        }
        match command {
            Command::BeginMacro { id, name, reply } => {
                let free = self.macro_owner.is_none()
                    && self.can_move()
                    && self.state() == Some(&State::Idle)
                    && self.jog.is_none()
                    && self
                        .conn
                        .as_ref()
                        .is_some_and(|c| c.outbox.is_empty() && c.queue.used() == 0);
                if free {
                    self.macro_owner = Some((id, name));
                }
                if reply.send(free).is_err() && free {
                    self.macro_owner = None;
                }
            }
            Command::MacroSend { owner, id, line } => {
                if self
                    .macro_owner
                    .as_ref()
                    .is_some_and(|(active, _)| *active == owner)
                {
                    self.send_line(id, line);
                } else {
                    self.emit(Event::LineDone {
                        id,
                        error: Some("macro is no longer active".into()),
                    });
                }
            }
            Command::EndMacro { id, stop } => {
                if self
                    .macro_owner
                    .as_ref()
                    .is_some_and(|(active, _)| *active == id)
                {
                    if stop {
                        self.begin_stop();
                    }
                    self.macro_owner = None;
                }
            }
            Command::Connect(path) => {
                if self.conn.is_some() {
                    self.lost("reconnecting".into());
                }
                self.want = Some(path.clone());
                self.connect(&path);
                if self.conn.is_none() {
                    self.emit(Event::Disconnected(format!("cannot open {path}")));
                }
            }
            Command::Attach { name, device } => {
                if self.conn.is_some() {
                    self.lost("reconnecting".into());
                }
                self.want = None;
                self.attach(&name, device.0);
            }
            Command::Subscribe(listener) => self.listeners.borrow_mut().push(listener),
            Command::Send { id, line } => self.send_line(id, line),
            Command::Disconnect => {
                self.want = None;
                self.lost("disconnected".into());
            }
            Command::Jog { delta, feed } => {
                if !self.can_move() || self.jog.is_some() {
                    return self.reject("jog needs an idle machine");
                }
                let line = self.dialect().map(|d| d.jog(delta, feed));
                if let Some(line) = line {
                    self.queue_line(line, Tag::Jog);
                }
            }
            Command::JogStart { direction, feed } => {
                if !self.can_move() {
                    return self.reject("jog needs an idle machine");
                }
                if self.jog.as_ref().is_some_and(|j| !j.releasing) {
                    return;
                }
                self.jog = Some(Continuous {
                    direction,
                    feed,
                    started: Instant::now(),
                    sent: 0,
                    releasing: false,
                });
            }
            Command::JogStop => {
                if let Some(jog) = self.jog.as_mut() {
                    jog.releasing = true;
                }
                if let Some(conn) = self.conn.as_mut() {
                    conn.outbox.retain(|(_, tag)| *tag != Tag::Jog);
                }
            }
            Command::GoToZero { feed } => {
                if !self.can_move() {
                    return self.reject("go to zero needs an idle machine");
                }
                let Some(d) = self.dialect() else { return };
                let below = self.wpos().is_some_and(|p| p[2] < 0.0);
                let lines = if below {
                    vec![
                        d.jog_to([None, None, Some(0.0)], feed),
                        d.jog_to([Some(0.0), Some(0.0), None], feed),
                    ]
                } else {
                    vec![
                        d.jog_to([Some(0.0), Some(0.0), None], feed),
                        d.jog_to([None, None, Some(0.0)], feed),
                    ]
                };
                for line in lines {
                    self.queue_line(line, Tag::Jog);
                }
            }
            Command::SetZero(axes) => {
                if !self.ready() || !self.run.is_idle() || self.state() != Some(&State::Idle) {
                    return self.reject("set zero needs an idle machine");
                }
                if let Some(line) = self.dialect().map(|d| d.set_zero(axes)) {
                    self.queue_line(line, Tag::System);
                }
            }
            Command::Home => {
                if !self.ready()
                    || !self.run.is_idle()
                    || !matches!(self.state(), Some(State::Idle | State::Alarm))
                {
                    return self.reject("home needs an idle machine or an alarm");
                }
                if let Some(line) = self.dialect().map(|d| d.home().to_string()) {
                    self.queue_line(line, Tag::System);
                }
            }
            Command::Unlock => {
                if !self.ready() || !self.run.is_idle() {
                    return self.reject("unlock is not possible now");
                }
                if let Some(line) = self.dialect().map(|d| d.unlock().to_string()) {
                    self.queue_line(line, Tag::System);
                }
            }
            Command::CheckMode => {
                if !self.ready()
                    || !self.run.is_idle()
                    || !matches!(self.state(), Some(State::Idle | State::Check))
                {
                    return self.reject("check mode needs an idle machine");
                }
                if let Some(line) = self.dialect().map(|d| d.check_mode().to_string()) {
                    self.queue_line(line, Tag::System);
                }
            }
            Command::ToggleSpindle { rpm } => {
                if !self.ready()
                    || !self.run.is_idle()
                    || self.state() != Some(&State::Idle)
                    || self.jog.is_some()
                    || self
                        .conn
                        .as_ref()
                        .is_some_and(|c| !c.outbox.is_empty() || !c.queue.is_empty())
                {
                    return self
                        .reject("spindle toggle needs an idle machine with no pending commands");
                }
                let Some(d) = self.dialect() else { return };
                let rpm = match self.status.as_ref().and_then(|s| s.spindle_state.as_ref()) {
                    Some(SpindleState::Off) => Some(rpm),
                    Some(SpindleState::Clockwise | SpindleState::Counterclockwise) => None,
                    None => return self.reject("spindle state is not available yet"),
                };
                if let Some(rpm) = rpm {
                    if d.laser_mode(&self.settings) {
                        return self.reject("spindle toggle is disabled in laser mode");
                    }
                    if !(rpm > 0.0 && rpm.is_finite()) {
                        return self.reject("set a spindle speed above 0 first");
                    }
                    if let Some(max) = d.spindle_max(&self.settings)
                        && rpm > max
                    {
                        return self.reject(&format!(
                            "spindle speed {rpm} is above the controller maximum {max}"
                        ));
                    }
                }
                let line = d.spindle(rpm);
                self.queue_line(line, Tag::System);
            }
            Command::Reset => self.safe_reset(),
            Command::Start { name, program } => self.start(name, program),
            Command::Hold => {
                if self.run.hold(HoldReason::User) || (self.ready() && self.run.is_idle()) {
                    self.realtime(Realtime::Hold);
                }
            }
            Command::Resume => {
                if self.run.resume() || (self.ready() && self.run.is_idle()) {
                    self.realtime(Realtime::Resume);
                }
            }
            Command::Stop => self.stop(),
            Command::ResetNow => {
                if let Run::Stopping {
                    phase: StopPhase::WaitStill,
                    ..
                } = self.run
                {
                    self.emit(Event::Notice(
                        "reset while the controller reports motion; position may be lost".into(),
                    ));
                    self.reset_now();
                } else {
                    self.reject("nothing is waiting to stop");
                }
            }
            Command::Override(r) => {
                if self.ready() {
                    self.realtime(r);
                }
            }
            Command::Quit => {}
        }
    }

    fn start(&mut self, name: String, program: Arc<Program>) {
        if let Some(issue) = self.validator.program(&program) {
            return self.reject(&issue.to_string());
        }
        if !self.ready() || self.jog.is_some() {
            return self.reject("not connected or busy");
        }
        if !matches!(self.state(), Some(State::Idle | State::Check)) {
            return self.reject("a job needs an idle machine");
        }
        let budget = self.dialect().map(|d| d.rx_buffer()).unwrap_or(0);
        if let Some(line) = program.lines.iter().find(|l| l.text.len() + 1 > budget) {
            return self.reject(&format!(
                "line {} is longer than the controller buffer",
                line.source
            ));
        }
        if program.lines.is_empty() {
            return self.reject("the program has nothing to send");
        }
        if !self.run.start(Job::new(name, program)) {
            self.reject("a job is already active");
        }
    }

    fn cancel_macro(&mut self) {
        if let Some((id, _)) = self.macro_owner.take() {
            self.emit(Event::MacroCancelled(id));
        }
    }

    fn stop(&mut self) {
        if self.macro_owner.is_some() {
            return self.begin_stop();
        }
        let still = self.state().is_some_and(State::is_still);
        match self.run {
            Run::Idle if still => {}
            Run::Stopping { .. } => {}
            _ => self.begin_stop(),
        }
    }

    fn safe_reset(&mut self) {
        let Some(conn) = self.conn.as_ref() else {
            return self.reject("not connected");
        };
        let silent = conn.last_status.elapsed() > STATUS_LOST;
        let still = self.state().is_some_and(State::is_still);
        if matches!(self.run, Run::Stopping { .. }) {
            return;
        }
        if (!self.run.is_idle() || !still) && !silent {
            return self.begin_stop();
        }
        self.reset_now();
    }

    fn begin_stop(&mut self) {
        self.cancel_macro();
        if !matches!(self.run, Run::Holding(..)) {
            self.realtime(Realtime::Hold);
        }
        self.jog = None;
        self.stall = None;
        self.drop_lines(false, "stopped");
        if let Some(conn) = self.conn.as_mut() {
            conn.outbox.clear();
        }
        self.run.stop(StopPhase::WaitStill);
    }

    fn reset_now(&mut self) {
        self.cancel_macro();
        self.realtime(Realtime::Reset);
        self.jog = None;
        self.drop_lines(false, "stopped");
        if let Some(conn) = self.conn.as_mut() {
            conn.outbox.clear();
        }
        self.run.stop(StopPhase::WaitBanner);
    }

    fn realtime(&mut self, r: Realtime) {
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        let Some(byte) = self.dialect.as_ref().and_then(|d| d.realtime(r)) else {
            return;
        };
        log::trace!("> {r:?}");
        if let Err(err) = conn.port.write_all(&[byte]) {
            self.lost(format!("write: {err}"));
        }
    }

    fn drop_lines(&mut self, in_flight: bool, why: &str) {
        let Some(conn) = self.conn.as_ref() else {
            return;
        };
        let mut ids: Vec<u64> = conn
            .outbox
            .iter()
            .filter_map(|(_, tag)| match tag {
                Tag::Line(id) => Some(*id),
                _ => None,
            })
            .collect();
        if in_flight {
            ids.extend(conn.queue.tags().filter_map(|tag| match tag {
                Tag::Line(id) => Some(*id),
                _ => None,
            }));
        }
        for id in ids {
            self.emit(Event::LineDone {
                id,
                error: Some(format!("dropped: {why}")),
            });
        }
    }

    fn send_line(&mut self, id: u64, line: String) {
        if let Some(error) = self
            .validator
            .command(&line)
            .into_iter()
            .find(|f| f.blocking)
        {
            self.emit(Event::LineDone {
                id,
                error: Some(error.message),
            });
            return;
        }
        let busy = !self.ready() || !self.run.is_idle() || self.jog.is_some();
        let text = if line.trim_start().starts_with('$') {
            Ok(line.trim().to_string())
        } else {
            crate::gcode::parse(&line)
                .map(|b| b.text)
                .map_err(|e| e.to_string())
        };
        let budget = self.dialect().map(|d| d.rx_buffer()).unwrap_or(0);
        let checked = match text {
            _ if busy => Err("the machine is busy or not connected".to_string()),
            Ok(t) if t.is_empty() => Err("the line has no G-code".to_string()),
            Ok(t) if t.len() + 1 > budget => Err("the line is too long".to_string()),
            other => other,
        };
        match checked {
            Ok(text) => self.queue_line(text, Tag::Line(id)),
            Err(error) => self.emit(Event::LineDone {
                id,
                error: Some(error),
            }),
        }
    }

    fn queue_line(&mut self, line: String, tag: Tag) {
        if let Some(conn) = self.conn.as_mut() {
            conn.outbox.push_back((line, tag));
        }
    }

    fn wpos(&self) -> Option<[f64; 3]> {
        let s = self.status.as_ref()?;
        s.wpos.or_else(|| {
            let m = s.mpos?;
            let w = self.wco?;
            Some([0, 1, 2].map(|i| m[i] - w[i]))
        })
    }

    fn mpos(&self) -> Option<[f64; 3]> {
        let s = self.status.as_ref()?;
        s.mpos.or_else(|| {
            let p = s.wpos?;
            let w = self.wco?;
            Some([0, 1, 2].map(|i| p[i] + w[i]))
        })
    }

    fn service(&mut self) -> io::Result<()> {
        let Some(conn) = self.conn.as_mut() else {
            return Ok(());
        };
        let mut buf = [0u8; 512];
        let lines = match conn.port.read(&mut buf) {
            Ok(0) => Vec::new(),
            Ok(n) => {
                conn.partial.extend_from_slice(&buf[..n]);
                let mut lines = Vec::new();
                while let Some(i) = conn.partial.iter().position(|&b| b == b'\n') {
                    let raw: Vec<u8> = conn.partial.drain(..=i).collect();
                    lines.push(String::from_utf8_lossy(&raw).trim().to_string());
                }
                lines
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Vec::new(),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Vec::new(),
            Err(e) => return Err(e),
        };
        for line in lines {
            log::trace!("< {line}");
            self.line(&line);
        }
        self.tick();
        self.pump()
    }

    fn line(&mut self, line: &str) {
        let message = match self.dialect.as_ref() {
            Some(d) => d.parse(line),
            None => dialect::Grbl11.parse(line),
        };
        if let Some(conn) = self.conn.as_mut()
            && (conn.link != Link::Ready || !matches!(message, Message::Status(_) | Message::Ok))
            && !line.is_empty()
        {
            conn.note(format!("< {line}"));
        }
        if self.dialect.is_none()
            && let Message::Status(_) = message
        {
            log::info!("status reply without a banner; assuming Grbl 1.1");
            self.dialect = dialect::create("Grbl 1.1");
            if let Some(conn) = self.conn.as_mut() {
                conn.version = "Grbl (no banner)".into();
            }
            self.sync();
        }
        match message {
            Message::Banner { name, version } => self.banner(&name, &version),
            Message::Ok => self.ack(None),
            Message::Error(code) => self.ack(Some(code)),
            Message::Alarm(code) => self.alarm(code),
            Message::Status(status) => self.status(status),
            Message::Setting(key, value) => {
                self.settings.insert(key, value);
                self.validate_controller();
            }
            Message::Msg(text) => self.emit(Event::Message(text)),
            Message::Probe { position, hit } => self.emit(Event::Probe {
                mpos: position,
                hit,
            }),
            Message::ParserState(text) => {
                self.parser_state = Some(text);
                self.validate_controller();
            }
            Message::Feedback(_) => {}
            Message::Other(text) => {
                if !text.is_empty() {
                    log::debug!("unhandled line {text:?}");
                }
            }
        }
    }

    fn banner(&mut self, name: &str, version: &str) {
        if let Some(status) = self.status.as_mut() {
            status.spindle_state = None;
        }
        self.parser_state = None;
        self.validate_controller();
        self.cancel_macro();
        self.drop_lines(true, "the controller was reset");
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        conn.queue.clear();
        conn.outbox.clear();
        conn.version = format!("{name} {version}");
        if self.dialect.is_none() {
            match dialect::detect(name, version) {
                Detected::Supported(id) => {
                    self.dialect = dialect::create(id);
                    if name != "Grbl" {
                        let notice = format!("{name} {version} is driven as {id}");
                        self.emit(Event::Notice(notice));
                    }
                }
                Detected::Unsupported(what) => {
                    self.want = None;
                    return self.lost(format!("{what} is not supported"));
                }
            }
        }
        self.jog = None;
        match std::mem::replace(&mut self.run, Run::Idle) {
            Run::Idle => {}
            Run::Stopping { job, .. } => {
                if let Some(job) = job {
                    self.emit(Event::JobStopped {
                        name: job.name,
                        acked: job.acked,
                    });
                }
            }
            other => {
                if let Some(job) = other.job() {
                    self.emit(Event::JobStopped {
                        name: job.name.clone(),
                        acked: job.acked,
                    });
                }
                self.emit(Event::Notice("the controller was reset".into()));
            }
        }
        self.sync();
    }

    fn sync(&mut self) {
        let (Some(conn), Some(d)) = (self.conn.as_mut(), self.dialect.as_ref()) else {
            return;
        };
        let settings = d.settings().to_string();
        let parser = d.parser_state().to_string();
        if conn.link != Link::Ready {
            conn.link = Link::Syncing;
            conn.outbox.push_back((settings, Tag::Settings));
        }
        conn.outbox.push_back((parser, Tag::ParserState));
        conn.last_poll = Instant::now() - POLL;
    }

    fn ack(&mut self, error: Option<u16>) {
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        let Some(tag) = conn.queue.ack() else {
            log::warn!("ack with nothing in flight");
            return;
        };
        let text = error.map(|c| {
            self.dialect
                .as_ref()
                .map(|d| d.error_text(c))
                .unwrap_or("error")
        });
        match tag {
            Tag::Job(index) => {
                let Some(job) = self.run.job_mut() else {
                    return;
                };
                job.acked = job.acked.max(index + 1);
                let source = job.program.lines.get(index).map(|l| l.source);
                if let (Some(code), Some(text)) = (error, text) {
                    job.errors += 1;
                    if matches!(self.run, Run::Running(_)) {
                        self.realtime(Realtime::Hold);
                        self.run.hold(HoldReason::Error {
                            code,
                            source: source.unwrap_or(0),
                        });
                    }
                    self.emit(Event::Error {
                        code,
                        text: text.to_string(),
                        source,
                    });
                }
            }
            Tag::Settings => {
                let rates = self.dialect().map(|d| d.rates(&self.settings));
                log::info!("settings read, rates {rates:?}");
            }
            Tag::ParserState => {
                if let Some(conn) = self.conn.as_mut()
                    && conn.link == Link::Syncing
                {
                    conn.link = Link::Ready;
                    let (dialect, version) = (
                        self.dialect
                            .as_ref()
                            .map(|d| d.name().to_string())
                            .unwrap_or_default(),
                        conn.version.clone(),
                    );
                    self.emit(Event::Connected { dialect, version });
                }
            }
            Tag::Line(id) => {
                let error = error.zip(text).map(|(c, t)| format!("error {c}: {t}"));
                self.emit(Event::LineDone { id, error });
            }
            Tag::Jog | Tag::System => {
                if let (Some(code), Some(text)) = (error, text) {
                    self.emit(Event::Error {
                        code,
                        text: text.to_string(),
                        source: None,
                    });
                }
            }
        }
    }

    fn alarm(&mut self, code: u16) {
        let text = self
            .dialect()
            .map(|d| d.alarm_text(code))
            .unwrap_or("alarm")
            .to_string();
        self.jog = None;
        self.drop_lines(false, "alarm");
        if let Some(conn) = self.conn.as_mut() {
            conn.outbox.clear();
        }
        if let Some(job) = self.run.job()
            && !matches!(self.run, Run::Stopping { .. })
        {
            let (name, acked) = (job.name.clone(), job.acked);
            self.run.finish();
            self.emit(Event::JobStopped { name, acked });
        }
        self.emit(Event::Alarm { code, text });
    }

    fn status(&mut self, mut status: Status) {
        self.status_sequence = self.status_sequence.wrapping_add(1);
        let before = self.status.as_ref();
        if status.spindle_state.is_none() {
            status.spindle_state = before.and_then(|s| s.spindle_state.clone());
        }
        if before.map(|s| &s.state) != Some(&status.state) {
            self.emit(Event::StateChanged {
                before: before.map(|s| s.state.clone()),
                after: status.state.clone(),
            });
        }
        let pins = before.map(|s| s.pins.clone()).unwrap_or_default();
        if pins != status.pins {
            self.emit(Event::PinsChanged {
                before: pins,
                after: status.pins.clone(),
            });
        }
        if let Some(conn) = self.conn.as_mut() {
            conn.last_status = Instant::now();
        }
        if let Some(w) = status.wco {
            self.wco = Some(w);
        }
        if let Some(o) = status.overrides {
            self.overrides = o;
        }
        let still = status.state.is_still();
        let state = status.state.clone();
        self.status = Some(status);

        if let Run::Stopping {
            phase: StopPhase::WaitStill,
            ..
        } = self.run
            && still
        {
            self.reset_now();
        }

        if let Run::Running(job) = &mut self.run
            && job.all_acked()
            && job.drained
            && matches!(state, State::Idle | State::Check)
        {
            let job = self.run.finish().expect("running job");
            self.emit(Event::JobDone {
                name: job.name,
                seconds: job.started.elapsed().as_secs_f64(),
                completed_cut: state == State::Idle && job.errors == 0,
            });
        } else if let Run::Running(job) = &mut self.run
            && job.all_acked()
        {
            job.drained = true;
        }
    }

    fn tick(&mut self) {
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        let now = Instant::now();
        match conn.link {
            Link::Opening if now - conn.opened > BANNER_WAIT && self.dialect.is_none() => {
                log::info!("no banner, probing with a status request");
                conn.note("> ? (no banner yet)".into());
                if conn.port.write_all(b"?").is_err() {
                    return self.lost("write failed".into());
                }
                conn.opened = now;
            }
            Link::Opening => {}
            Link::Syncing | Link::Ready => {
                if now - conn.last_poll >= POLL {
                    conn.last_poll = now;
                    self.realtime(Realtime::Status);
                }
            }
            Link::Offline => {}
        }
        if let Run::Stopping { phase, since, .. } = &self.run {
            let silent = self
                .conn
                .as_ref()
                .is_some_and(|c| c.last_status.elapsed() > STATUS_LOST);
            match phase {
                StopPhase::WaitStill if silent && since.elapsed() > STATUS_LOST => {
                    self.emit(Event::Notice(
                        "no status from the controller; reset sent without waiting".into(),
                    ));
                    self.reset_now();
                }
                StopPhase::WaitStill if since.elapsed() > STALL_FIRST => {
                    if self.stall.is_none_or(|t| t.elapsed() > STALL_AGAIN) {
                        let waited = since.elapsed().as_secs_f64();
                        self.stall = Some(Instant::now());
                        self.emit(Event::StopStalled { waited });
                    }
                }
                StopPhase::WaitBanner if since.elapsed() > BANNER_LOST => {
                    self.emit(Event::Notice("no restart message after reset".into()));
                    if let Some(job) = self.run.finish() {
                        self.emit(Event::JobStopped {
                            name: job.name,
                            acked: job.acked,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    fn pump(&mut self) -> io::Result<()> {
        let (Some(conn), Some(dialect)) = (self.conn.as_mut(), self.dialect.as_deref()) else {
            return Ok(());
        };
        while let Some((line, _)) = conn.outbox.front() {
            let sync = dialect.needs_sync(line);
            if !conn.queue.can_send(line, sync) {
                return Ok(());
            }
            let (line, tag) = conn.outbox.pop_front().expect("front");
            send(conn, &line, sync, tag)?;
        }
        if conn.link != Link::Ready {
            return Ok(());
        }
        if let Some(jog) = self.jog.as_mut() {
            let in_flight = conn.queue.tags().any(|t| *t == Tag::Jog);
            if jog.releasing {
                if !in_flight {
                    log::trace!("> JogCancel");
                    if let Some(b) = dialect.realtime(Realtime::JogCancel) {
                        conn.port.write_all(&[b])?;
                    }
                    self.jog = None;
                }
            } else {
                let allowed =
                    (jog.started.elapsed().as_secs_f64() / JOG_SLICE + JOG_AHEAD) as usize;
                let step = jog.feed / 60.0 * JOG_SLICE;
                let delta = jog.direction.map(|d| d * step);
                let line = dialect.jog(delta, jog.feed);
                if jog.sent < allowed && conn.queue.can_send(&line, false) {
                    send(conn, &line, false, Tag::Jog)?;
                    jog.sent += 1;
                }
            }
            return Ok(());
        }
        if let Run::Running(job) = &mut self.run {
            while let Some(line) = job.program.lines.get(job.next) {
                let sync = dialect.needs_sync(&line.text);
                if !conn.queue.can_send(&line.text, sync) {
                    break;
                }
                let text = line.text.clone();
                send(conn, &text, sync, Tag::Job(job.next))?;
                job.next += 1;
            }
        }
        Ok(())
    }

    fn publish(&mut self) {
        let conn = self.conn.as_ref();
        let job = self.run.job().map(|job| {
            let program = &job.program;
            JobView {
                name: job.name.clone(),
                total: program.lines.len(),
                sent: job.next,
                acked: job.acked,
                executing: self
                    .status
                    .as_ref()
                    .and_then(|status| status.simulated_job_line)
                    .filter(|&line| line < job.next),
                source: job
                    .acked
                    .checked_sub(1)
                    .and_then(|i| program.lines.get(i))
                    .map(|l| l.source)
                    .unwrap_or(0),
                source_lines: program.source_lines,
                seconds_left: program.seconds_after(job.acked),
                seconds_total: program.seconds,
                errors: job.errors,
            }
        });
        let validation_error = self.validation_error();
        let reports_valid = self.ready() && validation_error.is_none();
        let mut status = self.status.clone();
        if !reports_valid && let Some(s) = status.as_mut() {
            s.mpos = None;
            s.wpos = None;
            s.wco = None;
            s.feed = None;
        }
        let snapshot = Snapshot {
            port: conn
                .map(|c| c.path.clone())
                .or(self.want.clone())
                .unwrap_or_default(),
            link: conn.map(|c| c.link).unwrap_or_default(),
            dialect: self
                .dialect()
                .map(|d| d.name().to_string())
                .unwrap_or_default(),
            version: conn.map(|c| c.version.clone()).unwrap_or_default(),
            status,
            mpos: self.mpos().filter(|_| reports_valid),
            wpos: self.wpos().filter(|_| reports_valid),
            wco: self.wco.filter(|_| reports_valid),
            overrides: self.overrides,
            run: match &self.run {
                Run::Idle => RunView::Idle,
                Run::Running(_) => RunView::Running,
                Run::Holding(_, HoldReason::User) => RunView::Holding,
                Run::Holding(_, HoldReason::Error { .. }) => RunView::HeldOnError,
                Run::Stopping { .. } => RunView::Stopping,
            },
            job,
            validation_error: validation_error.filter(|_| self.ready()),
            status_sequence: self.status_sequence,
            macro_name: self.macro_owner.as_ref().map(|(_, name)| name.clone()),
            jogging: self.jog.is_some(),
            in_flight: conn.map(|c| c.queue.used()).unwrap_or(0),
            settings: self.settings.clone(),
            rates: self
                .dialect()
                .map(|d| d.rates(&self.settings))
                .unwrap_or_default(),
            spindle_max: self.dialect().and_then(|d| d.spindle_max(&self.settings)),
            traffic: conn
                .map(|c| c.traffic.iter().cloned().collect())
                .unwrap_or_default(),
        };
        if snapshot != self.published {
            *self.shared.lock().unwrap() = snapshot.clone();
            self.published = snapshot;
            (self.notify)();
        }
    }
}

fn send(conn: &mut Conn, line: &str, sync: bool, tag: Tag) -> io::Result<()> {
    log::trace!("> {line}");
    if !matches!(tag, Tag::Job(_)) {
        conn.note(format!("> {line}"));
    }
    let mut bytes = Vec::with_capacity(line.len() + 1);
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    if let Tag::Job(index) = tag
        && let Some(simulator) = conn.port.as_mut().simulator()
    {
        simulator.write_job_line(&bytes, index);
    } else {
        conn.port.write_all(&bytes)?;
    }
    conn.queue.push(line, sync, tag);
    Ok(())
}
