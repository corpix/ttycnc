use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};

const RX_SIZE: usize = 127;
const PLANNER: usize = 15;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub homing: bool,
    pub scale: f64,
    pub accel: f64,
    pub settings10: u8,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            homing: false,
            scale: 1.0,
            accel: 200.0,
            settings10: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Line(String),
    Hold { moving: bool },
    Resume,
    Reset { moving: bool },
    JogCancel,
    Override(u8),
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub lines: usize,
    pub max_rx: usize,
    pub overflows: usize,
    pub status_queries: usize,
    pub resets: usize,
    pub resets_losing_position: usize,
    pub setting_writes: Vec<String>,
    pub jogs: Vec<String>,
    pub holds: usize,
    pub resumes: usize,
    pub errors: Vec<(String, u16)>,
    pub events: Vec<Event>,
    pub mpos: [f64; 3],
    pub wco: [f64; 3],
    pub alarm: bool,
    pub state: String,
}

#[derive(Debug, Clone)]
struct Move {
    target: [f64; 3],
    feed: f64,
    jog: bool,
    dwell: f64,
}

struct Machine {
    options: Options,
    settings: BTreeMap<u16, String>,
    mpos: [f64; 3],
    wco: [f64; 3],
    absolute: bool,
    inches: bool,
    feed: f64,
    speed: f64,
    hold: bool,
    cancel_jog: bool,
    check: bool,
    alarm: bool,
    planner: VecDeque<Move>,
    rx: Vec<u8>,
    out: Vec<u8>,
    wco_changed: bool,
    ov_changed: bool,
    reports: usize,
    feed_ov: u16,
    rapid_ov: u16,
    spindle_ov: u16,
    stats: Stats,
}

fn words(line: &str) -> Vec<(char, f64)> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_alphabetic() {
            continue;
        }
        let mut n = String::new();
        while let Some(&d) = chars.peek() {
            if d.is_ascii_digit() || d == '.' || d == '-' || d == '+' {
                n.push(d);
                chars.next();
            } else {
                break;
            }
        }
        if let Ok(v) = n.parse() {
            out.push((c, v));
        }
    }
    out
}

fn get(ws: &[(char, f64)], letter: char) -> Option<f64> {
    ws.iter().find(|(c, _)| *c == letter).map(|(_, v)| *v)
}

fn has_g(ws: &[(char, f64)], g: f64) -> bool {
    ws.iter().any(|(c, v)| *c == 'G' && (v - g).abs() < 1e-6)
}

impl Machine {
    fn new(options: Options) -> Self {
        let mut settings = BTreeMap::new();
        for (k, v) in [
            (0, "10"),
            (1, "25"),
            (11, "0.010"),
            (12, "0.002"),
            (13, "0"),
            (20, "0"),
            (21, "0"),
            (22, if options.homing { "1" } else { "0" }),
            (110, "5000.000"),
            (111, "5000.000"),
            (112, "1000.000"),
            (120, "200.000"),
            (121, "200.000"),
            (122, "200.000"),
            (130, "200.000"),
            (131, "200.000"),
            (132, "200.000"),
        ] {
            settings.insert(k, v.to_string());
        }
        settings.insert(10, options.settings10.to_string());
        let mut m = Self {
            options,
            settings,
            mpos: [0.0; 3],
            wco: [0.0; 3],
            absolute: true,
            inches: false,
            feed: 0.0,
            speed: 0.0,
            hold: false,
            cancel_jog: false,
            check: false,
            alarm: options.homing,
            planner: VecDeque::new(),
            rx: Vec::new(),
            out: Vec::new(),
            wco_changed: true,
            ov_changed: true,
            reports: 0,
            feed_ov: 100,
            rapid_ov: 100,
            spindle_ov: 100,
            stats: Stats::default(),
        };
        m.banner();
        m
    }

    fn say(&mut self, line: &str) {
        self.out.extend_from_slice(line.as_bytes());
        self.out.extend_from_slice(b"\r\n");
    }

    fn banner(&mut self) {
        self.say("");
        self.say("Grbl 1.1h ['$' for help]");
        if self.alarm {
            self.say("[MSG:'$H'|'$X' to unlock]");
        }
    }

    fn moving(&self) -> bool {
        self.speed > 0.0 || (!self.planner.is_empty() && !self.hold)
    }

    fn state(&self) -> String {
        if self.alarm {
            "Alarm".into()
        } else if self.hold {
            if self.speed > 0.0 { "Hold:1" } else { "Hold:0" }.into()
        } else if self.check {
            "Check".into()
        } else if let Some(m) = self.planner.front() {
            if m.jog { "Jog" } else { "Run" }.into()
        } else {
            "Idle".into()
        }
    }

    fn status(&mut self) {
        self.stats.status_queries += 1;
        let mask: u8 = self.settings[&10].parse().unwrap_or(1);
        let mut fields = vec![self.state()];
        let p = if mask & 1 == 1 {
            ("MPos", self.mpos)
        } else {
            ("WPos", [0, 1, 2].map(|i| self.mpos[i] - self.wco[i]))
        };
        fields.push(format!("{}:{:.3},{:.3},{:.3}", p.0, p.1[0], p.1[1], p.1[2]));
        if mask & 2 == 2 {
            fields.push(format!(
                "Bf:{},{}",
                PLANNER - self.planner.len(),
                RX_SIZE - self.rx.len().min(RX_SIZE)
            ));
        }
        fields.push(format!("FS:{:.0},0", self.speed * 60.0));
        self.reports += 1;
        if self.wco_changed || self.reports.is_multiple_of(10) {
            fields.push(format!(
                "WCO:{:.3},{:.3},{:.3}",
                self.wco[0], self.wco[1], self.wco[2]
            ));
            self.wco_changed = false;
        } else if self.ov_changed || self.reports % 10 == 1 {
            fields.push(format!(
                "Ov:{},{},{}",
                self.feed_ov, self.rapid_ov, self.spindle_ov
            ));
            self.ov_changed = false;
        }
        let line = format!("<{}>", fields.join("|"));
        self.say(&line);
    }

    fn reset(&mut self) {
        let moving = self.moving();
        self.stats.resets += 1;
        self.stats.events.push(Event::Reset { moving });
        if moving {
            self.stats.resets_losing_position += 1;
            self.alarm = true;
            self.say("ALARM:3");
        }
        self.planner.clear();
        self.rx.clear();
        self.speed = 0.0;
        self.hold = false;
        self.cancel_jog = false;
        self.check = false;
        self.absolute = true;
        self.inches = false;
        self.feed_ov = 100;
        self.rapid_ov = 100;
        self.spindle_ov = 100;
        self.banner();
    }

    fn last_target(&self) -> [f64; 3] {
        self.planner.back().map(|m| m.target).unwrap_or(self.mpos)
    }

    fn target(&self, ws: &[(char, f64)], absolute: bool, machine: bool) -> [f64; 3] {
        let base = self.last_target();
        let mut t = base;
        let scale = if self.inches { 25.4 } else { 1.0 };
        for (i, axis) in ['X', 'Y', 'Z'].iter().enumerate() {
            if let Some(v) = get(ws, *axis) {
                let v = v * scale;
                t[i] = if !absolute {
                    base[i] + v
                } else if machine {
                    v
                } else {
                    v + self.wco[i]
                };
            }
        }
        t
    }

    fn needs_sync(line: &str) -> bool {
        (line.starts_with('$') && !line.starts_with("$J="))
            || line.contains("G4")
            || line.contains("G10")
    }

    fn execute(&mut self, line: &str) -> Result<(), u16> {
        if line.is_empty() {
            return Ok(());
        }
        if let Some(cmd) = line.strip_prefix('$') {
            return self.system(cmd);
        }
        if self.alarm {
            return Err(9);
        }
        let ws = words(line);
        for (c, v) in &ws {
            if *c == 'G'
                && ![
                    0.0, 1.0, 2.0, 3.0, 4.0, 10.0, 17.0, 18.0, 19.0, 20.0, 21.0, 53.0, 54.0, 80.0,
                    90.0, 91.0, 94.0,
                ]
                .iter()
                .any(|g| (g - v).abs() < 1e-6)
            {
                return Err(20);
            }
            if *c == 'M' && (v - 6.0).abs() < 1e-6 {
                return Err(20);
            }
        }
        if has_g(&ws, 20.0) {
            self.inches = true;
        }
        if has_g(&ws, 21.0) {
            self.inches = false;
        }
        if has_g(&ws, 90.0) {
            self.absolute = true;
        }
        if has_g(&ws, 91.0) {
            self.absolute = false;
        }
        if let Some(f) = get(&ws, 'F') {
            self.feed = f * if self.inches { 25.4 } else { 1.0 };
        }
        if has_g(&ws, 10.0) {
            if get(&ws, 'L') != Some(20.0) {
                return Err(28);
            }
            for (i, axis) in ['X', 'Y', 'Z'].iter().enumerate() {
                if let Some(v) = get(&ws, *axis) {
                    self.wco[i] = self.mpos[i] - v;
                }
            }
            self.wco_changed = true;
            return Ok(());
        }
        if has_g(&ws, 4.0) {
            if !self.check {
                self.planner.push_back(Move {
                    target: self.last_target(),
                    feed: 0.0,
                    jog: false,
                    dwell: get(&ws, 'P').unwrap_or(0.0),
                });
            }
            return Ok(());
        }
        let has_axes = ws.iter().any(|(c, _)| matches!(c, 'X' | 'Y' | 'Z'));
        if !has_axes {
            return Ok(());
        }
        let rapid = has_g(&ws, 0.0)
            || (!has_g(&ws, 1.0) && !has_g(&ws, 2.0) && !has_g(&ws, 3.0) && self.last_rapid());
        if !rapid && self.feed <= 0.0 {
            return Err(22);
        }
        let target = self.target(&ws, self.absolute, has_g(&ws, 53.0));
        if !self.check {
            let feed = if rapid {
                self.settings[&110].parse::<f64>().unwrap_or(500.0)
            } else {
                self.feed
            };
            self.planner.push_back(Move {
                target,
                feed: if rapid { -feed } else { feed },
                jog: false,
                dwell: 0.0,
            });
        }
        Ok(())
    }

    fn last_rapid(&self) -> bool {
        self.planner.back().map(|m| m.feed < 0.0).unwrap_or(false)
    }

    fn system(&mut self, cmd: &str) -> Result<(), u16> {
        match cmd {
            "$" => {
                let lines: Vec<String> = self
                    .settings
                    .iter()
                    .map(|(k, v)| format!("${k}={v}"))
                    .collect();
                for l in lines {
                    self.say(&l);
                }
                Ok(())
            }
            "G" => {
                let line = format!(
                    "[GC:G0 G54 G17 {} {} G94 M5 M9 T0 F{:.0} S0]",
                    if self.inches { "G20" } else { "G21" },
                    if self.absolute { "G90" } else { "G91" },
                    self.feed
                );
                self.say(&line);
                Ok(())
            }
            "X" => {
                if self.alarm {
                    self.alarm = false;
                    self.say("[MSG:Caution: Unlocked]");
                }
                Ok(())
            }
            "H" => {
                if self.settings[&22] != "1" {
                    return Err(5);
                }
                self.alarm = false;
                self.mpos = [0.0; 3];
                Ok(())
            }
            "C" => {
                if self.check {
                    self.say("[MSG:Disabled]");
                    self.reset();
                } else {
                    self.check = true;
                    self.say("[MSG:Enabled]");
                }
                Ok(())
            }
            _ if cmd.starts_with("J=") => {
                if self.alarm {
                    return Err(9);
                }
                let body = &cmd[2..];
                let ws = words(body);
                let Some(feed) = get(&ws, 'F') else {
                    return Err(16);
                };
                self.stats.jogs.push(format!("${cmd}"));
                let absolute = !body.contains("G91");
                let target = self.target(&ws, absolute, body.contains("G53"));
                self.planner.push_back(Move {
                    target,
                    feed,
                    jog: true,
                    dwell: 0.0,
                });
                Ok(())
            }
            _ => {
                if let Some((k, v)) = cmd.split_once('=')
                    && let Ok(k) = k.parse::<u16>()
                {
                    self.stats.setting_writes.push(format!("${cmd}"));
                    self.settings.insert(k, v.to_string());
                    return Ok(());
                }
                Err(3)
            }
        }
    }

    fn receive(&mut self, data: &[u8]) {
        for &b in data {
            match b {
                b'?' => self.status(),
                b'!' => {
                    self.stats.holds += 1;
                    self.stats.events.push(Event::Hold {
                        moving: self.moving(),
                    });
                    if self.planner.front().is_some_and(|m| m.jog) {
                        self.cancel_jog = true;
                    } else if !self.planner.is_empty() {
                        self.hold = true;
                    }
                }
                b'~' => {
                    self.stats.resumes += 1;
                    self.stats.events.push(Event::Resume);
                    self.hold = false;
                }
                0x18 => self.reset(),
                0x85 => {
                    self.stats.events.push(Event::JogCancel);
                    if self.planner.iter().any(|m| m.jog) {
                        self.cancel_jog = true;
                    }
                }
                0x90..=0x9D => {
                    self.stats.events.push(Event::Override(b));
                    self.override_byte(b);
                }
                b if b >= 0x80 => {}
                b => {
                    if self.rx.len() >= RX_SIZE {
                        self.stats.overflows += 1;
                        continue;
                    }
                    self.rx.push(b);
                    self.stats.max_rx = self.stats.max_rx.max(self.rx.len());
                }
            }
        }
    }

    fn override_byte(&mut self, b: u8) {
        let clamp = |v: i32, lo: i32, hi: i32| v.clamp(lo, hi) as u16;
        match b {
            0x90 => self.feed_ov = 100,
            0x91 => self.feed_ov = clamp(self.feed_ov as i32 + 10, 10, 200),
            0x92 => self.feed_ov = clamp(self.feed_ov as i32 - 10, 10, 200),
            0x93 => self.feed_ov = clamp(self.feed_ov as i32 + 1, 10, 200),
            0x94 => self.feed_ov = clamp(self.feed_ov as i32 - 1, 10, 200),
            0x95 => self.rapid_ov = 100,
            0x96 => self.rapid_ov = 50,
            0x97 => self.rapid_ov = 25,
            0x99 => self.spindle_ov = 100,
            0x9A => self.spindle_ov = clamp(self.spindle_ov as i32 + 10, 10, 200),
            0x9B => self.spindle_ov = clamp(self.spindle_ov as i32 - 10, 10, 200),
            0x9C => self.spindle_ov = clamp(self.spindle_ov as i32 + 1, 10, 200),
            0x9D => self.spindle_ov = clamp(self.spindle_ov as i32 - 1, 10, 200),
            _ => return,
        }
        self.ov_changed = true;
    }

    fn parse_lines(&mut self) {
        while let Some(idx) = self.rx.iter().position(|&b| b == b'\n') {
            if self.planner.len() >= PLANNER {
                break;
            }
            let raw = String::from_utf8_lossy(&self.rx[..idx]).to_string();
            let line: String = raw
                .trim()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_uppercase();
            if Self::needs_sync(&line) && !self.planner.is_empty() {
                break;
            }
            self.rx.drain(..=idx);
            self.stats.lines += 1;
            self.stats.events.push(Event::Line(line.clone()));
            match self.execute(&line) {
                Ok(()) => self.say("ok"),
                Err(code) => {
                    self.stats.errors.push((line, code));
                    self.say(&format!("error:{code}"));
                }
            }
        }
    }

    fn tick(&mut self, dt: f64) {
        let accel = self.options.accel;
        let mut budget = dt;
        while budget > 0.0 {
            let Some(mv) = self.planner.front_mut() else {
                self.speed = 0.0;
                self.cancel_jog = false;
                return;
            };
            if mv.dwell > 0.0 {
                if self.hold {
                    return;
                }
                let used = mv.dwell.min(budget);
                mv.dwell -= used;
                budget -= used;
                if mv.dwell <= 0.0 {
                    self.planner.pop_front();
                }
                continue;
            }
            let rate = if mv.feed < 0.0 {
                -mv.feed * self.rapid_ov as f64 / 100.0
            } else if mv.jog {
                mv.feed
            } else {
                mv.feed * self.feed_ov as f64 / 100.0
            } / 60.0;
            let stopping = self.hold || self.cancel_jog;
            self.speed = if stopping {
                (self.speed - accel * budget).max(0.0)
            } else {
                (self.speed + accel * budget).min(rate)
            };
            if self.speed == 0.0 {
                if self.cancel_jog {
                    self.planner.retain(|m| !m.jog);
                    self.cancel_jog = false;
                    continue;
                }
                if self.hold {
                    return;
                }
                self.speed = rate.min(accel * budget).max(1e-6);
            }
            let d: Vec<f64> = (0..3).map(|i| mv.target[i] - self.mpos[i]).collect();
            let dist = d.iter().map(|x| x * x).sum::<f64>().sqrt();
            let step = self.speed * budget;
            if dist <= step {
                self.mpos = mv.target;
                budget -= if self.speed > 0.0 {
                    dist / self.speed
                } else {
                    budget
                };
                self.planner.pop_front();
            } else {
                for (i, delta) in d.iter().enumerate() {
                    self.mpos[i] += delta * step / dist;
                }
                budget = 0.0;
            }
        }
    }

    fn inject_alarm(&mut self, code: u16) {
        self.planner.clear();
        self.speed = 0.0;
        self.hold = false;
        self.alarm = true;
        self.say(&format!("ALARM:{code}"));
    }
}

pub struct Sim {
    path: PathBuf,
    machine: Arc<Mutex<Machine>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sim {
    pub fn start(options: Options) -> Self {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).expect("openpt");
        grantpt(&master).expect("grantpt");
        unlockpt(&master).expect("unlockpt");
        let path = PathBuf::from(
            ptsname(&master, Vec::new())
                .expect("ptsname")
                .into_string()
                .expect("pts path"),
        );
        let slave = File::options()
            .read(true)
            .write(true)
            .open(&path)
            .expect("open pts");
        let mut termios = tcgetattr(&slave).expect("tcgetattr");
        termios.make_raw();
        tcsetattr(&slave, OptionalActions::Now, &termios).expect("tcsetattr");

        let machine = Arc::new(Mutex::new(Machine::new(options)));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let machine = machine.clone();
            let stop = stop.clone();
            std::thread::spawn(move || run(master, slave, machine, stop, options.scale))
        };
        Self {
            path,
            machine,
            stop,
            thread: Some(thread),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stats(&self) -> Stats {
        let m = self.machine.lock().unwrap();
        let mut stats = m.stats.clone();
        stats.mpos = m.mpos;
        stats.wco = m.wco;
        stats.alarm = m.alarm;
        stats.state = m.state();
        stats
    }

    pub fn alarm(&self, code: u16) {
        self.machine.lock().unwrap().inject_alarm(code);
    }

    pub fn wait_for(&self, timeout: Duration, mut f: impl FnMut(&Stats) -> bool) -> Stats {
        let deadline = Instant::now() + timeout;
        loop {
            let stats = self.stats();
            if f(&stats) {
                return stats;
            }
            if Instant::now() > deadline {
                panic!("simulator condition not reached: {stats:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(
    master: OwnedFd,
    _slave: File,
    machine: Arc<Mutex<Machine>>,
    stop: Arc<AtomicBool>,
    scale: f64,
) {
    let mut file = File::from(master);
    let mut last = Instant::now();
    let mut buf = [0u8; 4096];
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: 1_000_000,
    };
    while !stop.load(Ordering::Relaxed) {
        let readable = {
            let mut fds = [PollFd::new(&file, PollFlags::IN)];
            poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0
                && fds[0].revents().contains(PollFlags::IN)
        };
        let data = if readable {
            match file.read(&mut buf) {
                Ok(n) => &buf[..n],
                Err(_) => &buf[..0],
            }
        } else {
            &buf[..0]
        };
        let out = {
            let mut m = machine.lock().unwrap();
            m.receive(data);
            m.parse_lines();
            let now = Instant::now();
            let dt = (now - last).as_secs_f64() * scale;
            last = now;
            m.tick(dt);
            m.parse_lines();
            std::mem::take(&mut m.out)
        };
        if !out.is_empty() {
            let _ = file.write_all(&out);
        }
    }
}
