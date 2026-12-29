mod codes;
mod grbl11;

use std::collections::BTreeMap;

use crate::gcode::{Block, Rates, Severity};

pub use grbl11::Grbl11;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Idle,
    Run,
    Hold(u8),
    Jog,
    Alarm,
    Door(u8),
    Check,
    Home,
    Sleep,
    Unknown(String),
}

impl State {
    pub fn is_still(&self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Hold(0) | Self::Alarm | Self::Check | Self::Sleep | Self::Door(0)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overrides {
    pub feed: u16,
    pub rapid: u16,
    pub spindle: u16,
}

impl Default for Overrides {
    fn default() -> Self {
        Self {
            feed: 100,
            rapid: 100,
            spindle: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpindleState {
    Off,
    Clockwise,
    Counterclockwise,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub state: State,
    pub mpos: Option<[f64; 3]>,
    pub wpos: Option<[f64; 3]>,
    pub wco: Option<[f64; 3]>,
    pub feed: Option<f64>,
    pub spindle: Option<f64>,
    pub spindle_state: Option<SpindleState>,
    pub planner_free: Option<u16>,
    pub rx_free: Option<u16>,
    pub overrides: Option<Overrides>,
    pub pins: String,
    pub line: Option<u32>,
    pub(crate) simulated_job_line: Option<usize>,
}

impl Status {
    pub fn new(state: State) -> Self {
        Self {
            state,
            mpos: None,
            wpos: None,
            wco: None,
            feed: None,
            spindle: None,
            spindle_state: None,
            planner_free: None,
            rx_free: None,
            overrides: None,
            pins: String::new(),
            line: None,
            simulated_job_line: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Ok,
    Error(u16),
    Alarm(u16),
    Status(Status),
    Banner { name: String, version: String },
    Msg(String),
    Probe { position: [f64; 3], hit: bool },
    ParserState(String),
    Setting(u16, String),
    Feedback(String),
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Realtime {
    Status,
    Hold,
    Resume,
    Reset,
    JogCancel,
    FeedReset,
    FeedPlus10,
    FeedMinus10,
    FeedPlus1,
    FeedMinus1,
    RapidReset,
    Rapid50,
    Rapid25,
    SpindleReset,
    SpindlePlus10,
    SpindleMinus10,
    SpindlePlus1,
    SpindleMinus1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopSequence {
    HoldThenReset,
}

pub trait Dialect: Send {
    fn name(&self) -> &str;
    fn rx_buffer(&self) -> usize;
    fn max_line(&self) -> usize;
    fn parse(&self, line: &str) -> Message;
    fn realtime(&self, command: Realtime) -> Option<u8>;
    fn jog(&self, delta: [f64; 3], feed: f64) -> String;
    fn jog_to(&self, target: [Option<f64>; 3], feed: f64) -> String;
    fn set_zero(&self, axes: [bool; 3]) -> String;
    fn unlock(&self) -> &str;
    fn home(&self) -> &str;
    fn check_mode(&self) -> &str;
    fn spindle(&self, rpm: Option<f64>) -> String;
    fn spindle_max(&self, settings: &BTreeMap<u16, String>) -> Option<f64>;
    fn laser_mode(&self, settings: &BTreeMap<u16, String>) -> bool;
    fn settings(&self) -> &str;
    fn parser_state(&self) -> &str;
    fn stop(&self) -> StopSequence;
    fn needs_sync(&self, line: &str) -> bool;
    fn check(&self, block: &Block) -> Vec<(Severity, String)>;
    fn rates(&self, settings: &BTreeMap<u16, String>) -> Rates;
    fn error_text(&self, code: u16) -> &'static str;
    fn alarm_text(&self, code: u16) -> &'static str;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detected {
    Supported(&'static str),
    Unsupported(String),
}

pub fn detect(name: &str, version: &str) -> Detected {
    match name {
        "Grbl" if version.starts_with("1.1") => Detected::Supported("Grbl 1.1"),
        "GrblHAL" => Detected::Supported("Grbl 1.1"),
        _ => Detected::Unsupported(format!("{name} {version}")),
    }
}

pub fn create(name: &str) -> Option<Box<dyn Dialect>> {
    match name {
        "Grbl 1.1" => Some(Box::new(Grbl11)),
        _ => None,
    }
}
