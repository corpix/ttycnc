use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod arc;

use arc::ArcMove;

const RX_SIZE: usize = 127;
const PLANNER: usize = 15;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub homing: bool,
    pub scale: f64,
    pub accel: f64,
    pub settings10: u8,
    pub report_inches: bool,
    pub inches: bool,
    pub probe_z: Option<f64>,
    pub probe_bore: Option<([f64; 2], f64)>,
}

impl Options {
    fn probe_reach(&self, position: [f64; 3], direction: [f64; 3]) -> Option<f64> {
        let plane = self
            .probe_z
            .filter(|_| direction[2] < 0.0)
            .map(|z| (z - position[2]) / direction[2]);
        let bore = self.probe_bore.and_then(|(center, radius)| {
            let x = position[0] - center[0];
            let y = position[1] - center[1];
            let a = direction[0] * direction[0] + direction[1] * direction[1];
            let b = 2.0 * (x * direction[0] + y * direction[1]);
            let c = x * x + y * y - radius * radius;
            let discriminant = b * b - 4.0 * a * c;
            (a > 0.0 && discriminant >= 0.0).then(|| (-b + discriminant.sqrt()) / (2.0 * a))
        });
        plane
            .into_iter()
            .chain(bore)
            .filter(|d| *d >= 0.0)
            .min_by(f64::total_cmp)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            homing: false,
            scale: 1.0,
            accel: 200.0,
            settings10: 1,
            report_inches: false,
            inches: false,
            probe_z: None,
            probe_bore: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SimEvent {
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
    pub events: Vec<SimEvent>,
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
    probe: u8,
}

pub(crate) struct Machine {
    options: Options,
    settings: BTreeMap<u16, String>,
    mpos: [f64; 3],
    wco: [f64; 3],
    absolute: bool,
    inches: bool,
    motion: u8,
    plane: u8,
    feed: f64,
    speed: f64,
    hold: bool,
    stuck_hold: bool,
    pending_ok: bool,
    cancel_jog: bool,
    check_position: Option<[f64; 3]>,
    alarm: bool,
    planner: VecDeque<Move>,
    arc: Option<ArcMove>,
    rx: Vec<u8>,
    out: Vec<u8>,
    wco_changed: bool,
    ov_changed: bool,
    reports: usize,
    feed_ov: u16,
    rapid_ov: u16,
    spindle_ov: u16,
    spindle_mode: u8,
    spindle_speed: f64,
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
            (30, "24000"),
            (31, "0"),
            (32, "0"),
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
        settings.insert(13, u8::from(options.report_inches).to_string());
        let mut m = Self {
            options,
            settings,
            mpos: [0.0; 3],
            wco: [0.0; 3],
            absolute: true,
            inches: options.inches,
            motion: 0,
            plane: 17,
            feed: 0.0,
            speed: 0.0,
            hold: false,
            stuck_hold: false,
            pending_ok: false,
            cancel_jog: false,
            check_position: None,
            alarm: options.homing,
            planner: VecDeque::new(),
            arc: None,
            rx: Vec::new(),
            out: Vec::new(),
            wco_changed: true,
            ov_changed: true,
            reports: 0,
            feed_ov: 100,
            rapid_ov: 100,
            spindle_ov: 100,
            spindle_mode: 5,
            spindle_speed: 0.0,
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
            if self.speed > 0.0 || self.stuck_hold {
                "Hold:1"
            } else {
                "Hold:0"
            }
            .into()
        } else if self.check_position.is_some() {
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
        let rpm = if self.spindle_mode == 5 {
            0.0
        } else {
            self.spindle_speed * f64::from(self.spindle_ov) / 100.0
        };
        fields.push(format!("FS:{:.0},{rpm:.0}", self.speed * 60.0));
        if self.touching() {
            fields.push("Pn:P".into());
        }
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
            match self.spindle_mode {
                _ if self.spindle_speed <= 0.0 => {}
                3 => fields.push("A:S".into()),
                4 => fields.push("A:C".into()),
                _ => {}
            }
        }
        let line = format!("<{}>", fields.join("|"));
        self.say(&line);
    }

    fn reset(&mut self) {
        let moving = self.moving();
        self.stats.resets += 1;
        self.stats.events.push(SimEvent::Reset { moving });
        if moving {
            self.stats.resets_losing_position += 1;
            self.alarm = true;
            self.say("ALARM:3");
        }
        self.planner.clear();
        self.arc = None;
        self.rx.clear();
        self.speed = 0.0;
        self.hold = false;
        self.cancel_jog = false;
        self.check_position = None;
        self.absolute = true;
        self.inches = false;
        self.motion = 0;
        self.plane = 17;
        self.feed_ov = 100;
        self.rapid_ov = 100;
        self.spindle_ov = 100;
        self.spindle_mode = 5;
        self.spindle_speed = 0.0;
        self.ov_changed = true;
        self.banner();
    }

    fn last_target(&self) -> [f64; 3] {
        self.check_position
            .or_else(|| self.planner.back().map(|m| m.target))
            .unwrap_or(self.mpos)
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
            || line.contains("G38")
            || words(line).iter().any(|(letter, value)| {
                *letter == 'M' && matches!(*value, 2.0 | 3.0 | 4.0 | 5.0 | 30.0)
            })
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
                    0.0, 1.0, 2.0, 3.0, 4.0, 10.0, 17.0, 18.0, 19.0, 20.0, 21.0, 38.2, 38.3, 53.0,
                    54.0, 80.0, 90.0, 91.0, 94.0,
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
        let plane = [17, 18, 19]
            .into_iter()
            .find(|&g| has_g(&ws, f64::from(g)))
            .unwrap_or(self.plane);
        self.plane = plane;
        if let Some(f) = get(&ws, 'F') {
            self.feed = f * if self.inches { 25.4 } else { 1.0 };
        }
        if self.check_position.is_none() {
            if let Some(speed) = get(&ws, 'S') {
                self.spindle_speed = speed;
            }
            if let Some(mode) = get(&ws, 'M') {
                match mode {
                    3.0 => self.spindle_mode = 3,
                    4.0 => self.spindle_mode = 4,
                    2.0 | 5.0 | 30.0 => self.spindle_mode = 5,
                    _ => {}
                }
                self.ov_changed = true;
            }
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
            if self.check_position.is_none() {
                self.planner.push_back(Move {
                    target: self.last_target(),
                    feed: 0.0,
                    jog: false,
                    dwell: get(&ws, 'P').unwrap_or(0.0),
                    probe: 0,
                });
            }
            return Ok(());
        }
        let has_axes = ws.iter().any(|(c, _)| matches!(c, 'X' | 'Y' | 'Z'));
        if has_g(&ws, 38.2) || has_g(&ws, 38.3) {
            if !has_axes {
                return Err(26);
            }
            if self.feed <= 0.0 {
                return Err(22);
            }
            let target = self.target(&ws, self.absolute, false);
            if self.check_position.is_some() {
                self.check_position = Some(target);
                return Ok(());
            }
            if self.touching() {
                self.alarm = true;
                self.say("ALARM:4");
                return Ok(());
            }
            self.planner.push_back(Move {
                target,
                feed: self.feed,
                jog: false,
                dwell: 0.0,
                probe: if has_g(&ws, 38.2) { 2 } else { 3 },
            });
            self.pending_ok = true;
            return Ok(());
        }
        let explicit_motion = [0, 1, 2, 3, 80]
            .into_iter()
            .find(|&g| has_g(&ws, f64::from(g)));
        let motion = explicit_motion.unwrap_or(self.motion);
        let arc = matches!(motion, 2 | 3);
        let machine = has_g(&ws, 53.0);
        if machine && !matches!(motion, 0 | 1) {
            return Err(30);
        }
        if !(has_axes || arc && explicit_motion.is_some()) {
            self.motion = motion;
            return Ok(());
        }
        if motion == 80 {
            return Err(31);
        }
        let rapid = motion == 0;
        if !rapid && self.feed <= 0.0 {
            return Err(22);
        }
        let target = self.target(&ws, self.absolute, machine);
        if arc {
            if !has_axes {
                return Err(26);
            }
            let axes = match plane {
                18 => [2, 0, 1],
                19 => [1, 2, 0],
                _ => [0, 1, 2],
            };
            let tolerance = self.settings[&12]
                .parse::<f64>()
                .ok()
                .filter(|t| t.is_finite() && *t > 0.0)
                .unwrap_or(0.002);
            let arc = ArcMove::new(
                self.last_target(),
                target,
                &ws,
                axes,
                motion == 2,
                if self.inches { 25.4 } else { 1.0 },
                tolerance,
            )?;
            if self.check_position.is_some() {
                self.check_position = Some(target);
            } else {
                self.arc = Some(arc);
            }
            self.motion = motion;
            return Ok(());
        }
        self.motion = motion;
        if self.check_position.is_some() {
            self.check_position = Some(target);
        } else {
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
                probe: 0,
            });
        }
        Ok(())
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
                    "[GC:G{} G54 G{} {} {} G94 M{} M9 T0 F{:.0} S{:.0}]",
                    self.motion,
                    self.plane,
                    if self.inches { "G20" } else { "G21" },
                    if self.absolute { "G90" } else { "G91" },
                    self.spindle_mode,
                    self.feed,
                    self.spindle_speed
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
                if self.check_position.is_some() {
                    self.say("[MSG:Disabled]");
                    self.reset();
                } else {
                    self.check_position = Some(self.mpos);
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
                    probe: 0,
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
                    self.stats.events.push(SimEvent::Hold {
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
                    self.stats.events.push(SimEvent::Resume);
                    self.hold = false;
                }
                0x18 => self.reset(),
                0x85 => {
                    self.stats.events.push(SimEvent::JogCancel);
                    if self.planner.iter().any(|m| m.jog) {
                        self.cancel_jog = true;
                    }
                }
                0x90..=0x9D => {
                    self.stats.events.push(SimEvent::Override(b));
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

    fn touching(&self) -> bool {
        self.options
            .probe_z
            .is_some_and(|z| self.mpos[2] <= z + 1e-9)
            || self.options.probe_bore.is_some_and(|(center, radius)| {
                (self.mpos[0] - center[0]).hypot(self.mpos[1] - center[1]) >= radius - 1e-9
            })
    }

    fn probe_done(&mut self, at: [f64; 3], hit: bool, alarm: bool) {
        self.say(&format!(
            "[PRB:{:.3},{:.3},{:.3}:{}]",
            at[0],
            at[1],
            at[2],
            u8::from(hit)
        ));
        if alarm {
            self.alarm = true;
            self.say("ALARM:5");
        }
        self.say("ok");
        self.pending_ok = false;
    }

    fn parse_lines(&mut self) {
        self.queue_arc_segments();
        while let Some(idx) = self.rx.iter().position(|&b| b == b'\n') {
            if self.pending_ok || self.arc.is_some() {
                break;
            }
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
            self.stats.events.push(SimEvent::Line(line.clone()));
            match self.execute(&line) {
                Ok(()) if self.arc.is_some() => self.queue_arc_segments(),
                Ok(()) if self.pending_ok => {}
                Ok(()) => self.say("ok"),
                Err(code) => {
                    self.stats.errors.push((line, code));
                    self.say(&format!("error:{code}"));
                }
            }
        }
    }

    fn queue_arc_segments(&mut self) {
        while self.planner.len() < PLANNER {
            let Some(arc) = self.arc.as_mut() else {
                break;
            };
            let (target, last) = arc.next_target();
            self.planner.push_back(Move {
                target,
                feed: self.feed,
                jog: false,
                dwell: 0.0,
                probe: 0,
            });
            if last {
                self.arc = None;
                self.say("ok");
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
            let probe = mv.probe;
            let target = mv.target;
            let d: Vec<f64> = (0..3).map(|i| target[i] - self.mpos[i]).collect();
            let dist = d.iter().map(|x| x * x).sum::<f64>().sqrt();
            let step = self.speed * budget;
            if probe != 0 && dist > 0.0 {
                let u = [0, 1, 2].map(|i| d[i] / dist);
                if let Some(reach) = self.options.probe_reach(self.mpos, u)
                    && reach <= step.min(dist)
                {
                    let contact = [0, 1, 2].map(|i| self.mpos[i] + u[i] * reach);
                    let coast = (self.speed * self.speed / (2.0 * accel)).min(dist - reach);
                    self.mpos = [0, 1, 2].map(|i| contact[i] + u[i] * coast);
                    self.speed = 0.0;
                    self.planner.pop_front();
                    self.probe_done(contact, true, false);
                    return;
                }
            }
            if dist <= step {
                self.mpos = mv.target;
                budget -= if self.speed > 0.0 {
                    dist / self.speed
                } else {
                    budget
                };
                self.planner.pop_front();
                if probe != 0 {
                    self.speed = 0.0;
                    self.probe_done(target, false, probe == 2);
                    return;
                }
                self.queue_arc_segments();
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
        self.arc = None;
        self.speed = 0.0;
        self.hold = false;
        self.alarm = true;
        self.say(&format!("ALARM:{code}"));
    }
}

#[derive(Clone)]
pub struct Sim {
    machine: Arc<Mutex<Machine>>,
}

impl Sim {
    pub fn new(options: Options) -> Self {
        Self {
            machine: Arc::new(Mutex::new(Machine::new(options))),
        }
    }

    pub fn device(&self) -> Device {
        Device {
            machine: self.machine.clone(),
            last: Instant::now(),
        }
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

    pub fn stick_hold(&self, stuck: bool) {
        self.machine.lock().unwrap().stuck_hold = stuck;
    }
}

pub struct Device {
    machine: Arc<Mutex<Machine>>,
    last: Instant,
}

impl Device {
    fn step(&mut self) -> Vec<u8> {
        let mut m = self.machine.lock().unwrap();
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64() * m.options.scale;
        self.last = now;
        m.parse_lines();
        m.tick(dt);
        m.parse_lines();
        std::mem::take(&mut m.out)
    }
}

impl Read for Device {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let deadline = Instant::now() + Duration::from_millis(5);
        loop {
            let out = self.step();
            if !out.is_empty() {
                let n = out.len().min(buf.len());
                buf[..n].copy_from_slice(&out[..n]);
                if n < out.len() {
                    let mut m = self.machine.lock().unwrap();
                    let rest = out[n..].to_vec();
                    m.out.splice(0..0, rest);
                }
                return Ok(n);
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Write for Device {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.machine.lock().unwrap().receive(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_line(device: &mut Device) -> String {
        let mut line = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut byte = [0u8; 1];
        while Instant::now() < deadline {
            match device.read(&mut byte) {
                Ok(1) if byte[0] == b'\n' => break,
                Ok(1) => line.push(byte[0]),
                _ => {}
            }
        }
        String::from_utf8_lossy(&line).trim().to_string()
    }

    #[test]
    fn reports_positions_along_a_clockwise_arc() {
        let mut machine = Machine::new(Options::default());
        machine.receive(b"G0 X-0.500 Y100.658\n");
        machine.parse_lines();
        machine.tick(5.0);
        assert_eq!(machine.mpos, [-0.5, 100.658, 0.0]);
        machine.out.clear();

        machine.receive(b"G2 X202.500 Y100.658 I101.500 J0 F6000\n");
        machine.parse_lines();
        assert_eq!(machine.planner.len(), PLANNER);
        assert!(machine.out.is_empty());
        machine.tick(1.0);
        assert_eq!(machine.state(), "Run");
        let [x, y, _] = machine.mpos;
        assert!(y > 160.0, "{:?}", machine.mpos);
        assert!(((x - 101.0).hypot(y - 100.658) - 101.5).abs() < 0.003);
        machine.receive(b"?");
        let report = format!("<Run|MPos:{x:.3},{y:.3},0.000|");
        assert!(String::from_utf8_lossy(&machine.out).starts_with(&report));

        machine.receive(b"!");
        machine.tick(1.0);
        assert_eq!(machine.state(), "Hold:0");
        assert_eq!(machine.mpos, [x, y, 0.0]);
        machine.receive(b"~");
        machine.out.clear();
        machine.tick(10.0);
        assert_eq!(machine.state(), "Idle");
        assert_eq!(machine.mpos, [202.5, 100.658, 0.0]);
        assert_eq!(machine.out, b"ok\r\n");
    }

    #[test]
    fn follows_a_modal_radius_arc_in_the_zx_plane() {
        let mut machine = Machine::new(Options::default());
        machine.receive(b"G0 X10\nG18 G3 X-10 Y6 R10 F600\n");
        machine.parse_lines();
        machine.tick(5.0);
        assert_eq!(machine.mpos, [-10.0, 6.0, 0.0]);

        machine.receive(b"G91 X20 Y-6 R10\n");
        machine.parse_lines();
        machine.tick(1.6);
        let [x, y, z] = machine.mpos;
        assert!(x.abs() < 0.5 && (y - 3.0).abs() < 0.1 && z > 9.9);
        assert!((x.hypot(z) - 10.0).abs() < 0.003);
        machine.tick(5.0);
        assert_eq!(machine.mpos, [10.0, 0.0, 0.0]);
    }

    #[test]
    fn checks_arc_geometry_from_the_previous_target_without_moving() {
        let mut machine = Machine::new(Options::default());
        machine.receive(b"$C\nG0 X10\nG2 X-10 I-10 F600\nX10 I10\nX11 I10\n");
        machine.parse_lines();
        assert_eq!(machine.state(), "Check");
        assert!(machine.planner.is_empty());
        assert_eq!(machine.mpos, [0.0; 3]);
        assert_eq!(machine.stats.errors, [("X11I10".into(), 33)]);
    }

    #[test]
    fn answers_and_moves() {
        let sim = Sim::new(Options {
            scale: 50.0,
            ..Options::default()
        });
        let mut d = sim.device();
        assert_eq!(read_line(&mut d), "");
        assert_eq!(read_line(&mut d), "Grbl 1.1h ['$' for help]");
        d.write_all(b"G1 X10 F1000\n").unwrap();
        assert_eq!(read_line(&mut d), "ok");
        let deadline = Instant::now() + Duration::from_secs(2);
        while sim.stats().state != "Idle" || sim.stats().mpos[0] != 10.0 {
            assert!(Instant::now() < deadline, "{:?}", sim.stats());
            let _ = d.read(&mut [0u8; 64]);
        }
        d.write_all(b"?").unwrap();
        let status = read_line(&mut d);
        assert!(
            status.starts_with("<Idle|MPos:10.000,0.000,0.000|"),
            "{status}"
        );
        d.write_all(b"G1 X0\nM6\n").unwrap();
        assert_eq!(read_line(&mut d), "ok");
        assert_eq!(read_line(&mut d), "error:20");
    }

    #[test]
    fn overflow_is_counted() {
        let sim = Sim::new(Options::default());
        let mut d = sim.device();
        d.write_all(&[b'G'; 130]).unwrap();
        assert_eq!(sim.stats().overflows, 3);
        assert_eq!(sim.stats().max_rx, 127);
    }

    fn run_until_quiet(d: &mut Device) -> String {
        let mut out = String::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut buf = [0u8; 256];
        while Instant::now() < deadline {
            if let Ok(n) = d.read(&mut buf) {
                out.push_str(&String::from_utf8_lossy(&buf[..n]));
                if out.contains("ok\r\n") && !out.trim_end().ends_with(']') {
                    break;
                }
            }
        }
        out
    }

    #[test]
    fn probe_stops_on_the_surface() {
        let sim = Sim::new(Options {
            scale: 20.0,
            probe_z: Some(-5.0),
            ..Options::default()
        });
        let mut d = sim.device();
        let _ = read_line(&mut d);
        let _ = read_line(&mut d);
        d.write_all(b"G38.2 Z-20 F300\n").unwrap();
        let out = run_until_quiet(&mut d);
        assert!(out.contains("[PRB:0.000,0.000,-5.000:1]"), "{out}");
        assert!(out.find("[PRB").unwrap() < out.find("ok").unwrap());
        let z = sim.stats().mpos[2];
        assert!(z < -5.0 && z > -5.5, "coasted to {z}");
        d.write_all(b"?").unwrap();
        assert!(read_line(&mut d).contains("Pn:P"));
        d.write_all(b"G38.2 Z-20 F300\n").unwrap();
        let out = run_until_quiet(&mut d);
        assert!(out.contains("ALARM:4"), "{out}");
    }

    #[test]
    fn probe_miss_raises_alarm_for_g38_2_only() {
        let sim = Sim::new(Options {
            scale: 20.0,
            probe_z: Some(-50.0),
            ..Options::default()
        });
        let mut d = sim.device();
        let _ = read_line(&mut d);
        let _ = read_line(&mut d);
        d.write_all(b"G38.3 Z-2 F600\n").unwrap();
        let out = run_until_quiet(&mut d);
        assert!(
            out.contains("[PRB:0.000,0.000,-2.000:0]") && !out.contains("ALARM"),
            "{out}"
        );
        d.write_all(b"G38.2 Z-4 F600\n").unwrap();
        let out = run_until_quiet(&mut d);
        assert!(out.contains(":0]") && out.contains("ALARM:5"), "{out}");
        assert!(sim.stats().alarm);
    }

    #[test]
    fn stuck_hold_reports_moving() {
        let sim = Sim::new(Options::default());
        let mut d = sim.device();
        d.write_all(b"G1 X10 F600\n").unwrap();
        let _ = d.read(&mut [0u8; 64]);
        sim.stick_hold(true);
        d.write_all(b"!").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let _ = d.read(&mut [0u8; 256]);
        assert_eq!(sim.stats().state, "Hold:1");
    }
}
