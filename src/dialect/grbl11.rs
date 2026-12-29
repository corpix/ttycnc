use std::collections::BTreeMap;

use super::{
    Dialect, Message, Overrides, Realtime, SpindleState, State, Status, StopSequence, codes,
};
use crate::gcode::{Block, Rates, Severity};

pub struct Grbl11;

const AXES: [char; 3] = ['X', 'Y', 'Z'];

const G_CODES: &[f64] = &[
    0.0, 1.0, 2.0, 3.0, 4.0, 10.0, 17.0, 18.0, 19.0, 20.0, 21.0, 28.0, 28.1, 30.0, 30.1, 38.2,
    38.3, 38.4, 38.5, 40.0, 43.1, 49.0, 53.0, 54.0, 55.0, 56.0, 57.0, 58.0, 59.0, 61.0, 80.0, 90.0,
    91.0, 91.1, 92.0, 92.1, 93.0, 94.0,
];
const M_CODES: &[f64] = &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 8.0, 9.0, 30.0, 56.0];
const LETTERS: &str = "FGIJKLMNPRSTXYZ";

fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok()
}

fn triple(s: &str) -> Option<[f64; 3]> {
    let mut it = s.split(',').map(number);
    let p = [it.next()??, it.next()??, it.next()??];
    Some(p)
}

fn format_axis(out: &mut String, letter: char, value: f64) {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    out.push(letter);
    out.push_str(text);
}

fn state(text: &str) -> State {
    let (name, sub) = match text.split_once(':') {
        Some((n, s)) => (n, s.parse().unwrap_or(0)),
        None => (text, 0),
    };
    match name {
        "Idle" => State::Idle,
        "Run" => State::Run,
        "Hold" => State::Hold(sub),
        "Jog" => State::Jog,
        "Alarm" => State::Alarm,
        "Door" => State::Door(sub),
        "Check" => State::Check,
        "Home" => State::Home,
        "Sleep" => State::Sleep,
        _ => State::Unknown(text.to_string()),
    }
}

fn status(body: &str) -> Option<Status> {
    let mut fields = body.split('|');
    let mut status = Status::new(state(fields.next()?));
    for field in fields {
        let (key, value) = field.split_once(':')?;
        match key {
            "MPos" => status.mpos = triple(value),
            "WPos" => status.wpos = triple(value),
            "WCO" => status.wco = triple(value),
            "FS" => {
                let (f, s) = value.split_once(',')?;
                status.feed = number(f);
                status.spindle = number(s);
            }
            "F" => status.feed = number(value),
            "Bf" => {
                let (p, r) = value.split_once(',')?;
                status.planner_free = p.parse().ok();
                status.rx_free = r.parse().ok();
            }
            "Ov" => {
                let mut it = value.split(',').map(|v| v.parse().ok());
                status.overrides = Some(Overrides {
                    feed: it.next()??,
                    rapid: it.next()??,
                    spindle: it.next()??,
                });
            }
            "Pn" => status.pins = value.to_string(),
            "A" => {
                status.spindle_state = Some(if value.contains('S') {
                    SpindleState::Clockwise
                } else if value.contains('C') {
                    SpindleState::Counterclockwise
                } else {
                    SpindleState::Off
                });
            }
            "Ln" => status.line = value.parse().ok(),
            "SimLine" => status.simulated_job_line = value.parse().ok(),
            _ => {}
        }
    }
    if status.overrides.is_some() && status.spindle_state.is_none() {
        status.spindle_state = Some(SpindleState::Off);
    }
    Some(status)
}

impl Dialect for Grbl11 {
    fn name(&self) -> &str {
        "Grbl 1.1"
    }

    fn rx_buffer(&self) -> usize {
        127
    }

    fn max_line(&self) -> usize {
        79
    }

    fn parse(&self, line: &str) -> Message {
        let line = line.trim();
        if line == "ok" {
            return Message::Ok;
        }
        if let Some(code) = line.strip_prefix("error:") {
            return Message::Error(code.parse().unwrap_or(0));
        }
        if let Some(code) = line.strip_prefix("ALARM:") {
            return Message::Alarm(code.parse().unwrap_or(0));
        }
        if let Some(body) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')) {
            return match status(body) {
                Some(s) => Message::Status(s),
                None => Message::Other(line.to_string()),
            };
        }
        if let Some(body) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let (key, value) = body.split_once(':').unwrap_or((body, ""));
            return match key {
                "MSG" => Message::Msg(value.to_string()),
                "GC" => Message::ParserState(value.to_string()),
                "PRB" => {
                    let (pos, hit) = value.rsplit_once(':').unwrap_or((value, "0"));
                    match triple(pos) {
                        Some(position) => Message::Probe {
                            position,
                            hit: hit == "1",
                        },
                        None => Message::Other(line.to_string()),
                    }
                }
                _ => Message::Feedback(body.to_string()),
            };
        }
        if let Some((key, value)) = line.strip_prefix('$').and_then(|l| l.split_once('='))
            && let Ok(key) = key.parse()
        {
            return Message::Setting(key, value.to_string());
        }
        if line.starts_with("Grbl")
            && let Some((name, rest)) = line.split_once(' ')
        {
            let version = rest.split_whitespace().next().unwrap_or("");
            if version.starts_with(|c: char| c.is_ascii_digit()) {
                return Message::Banner {
                    name: name.to_string(),
                    version: version.to_string(),
                };
            }
        }
        Message::Other(line.to_string())
    }

    fn realtime(&self, command: Realtime) -> Option<u8> {
        Some(match command {
            Realtime::Status => b'?',
            Realtime::Hold => b'!',
            Realtime::Resume => b'~',
            Realtime::Reset => 0x18,
            Realtime::JogCancel => 0x85,
            Realtime::FeedReset => 0x90,
            Realtime::FeedPlus10 => 0x91,
            Realtime::FeedMinus10 => 0x92,
            Realtime::FeedPlus1 => 0x93,
            Realtime::FeedMinus1 => 0x94,
            Realtime::RapidReset => 0x95,
            Realtime::Rapid50 => 0x96,
            Realtime::Rapid25 => 0x97,
            Realtime::SpindleReset => 0x99,
            Realtime::SpindlePlus10 => 0x9A,
            Realtime::SpindleMinus10 => 0x9B,
            Realtime::SpindlePlus1 => 0x9C,
            Realtime::SpindleMinus1 => 0x9D,
        })
    }

    fn jog(&self, delta: [f64; 3], feed: f64) -> String {
        let mut out = String::from("$J=G91G21");
        for (i, d) in delta.iter().enumerate() {
            if *d != 0.0 {
                format_axis(&mut out, AXES[i], *d);
            }
        }
        format_axis(&mut out, 'F', feed);
        out
    }

    fn jog_to(&self, target: [Option<f64>; 3], feed: f64) -> String {
        let mut out = String::from("$J=G90G21");
        for (i, t) in target.iter().enumerate() {
            if let Some(t) = t {
                format_axis(&mut out, AXES[i], *t);
            }
        }
        format_axis(&mut out, 'F', feed);
        out
    }

    fn set_zero(&self, axes: [bool; 3]) -> String {
        let mut out = String::from("G10L20P0");
        for (i, on) in axes.iter().enumerate() {
            if *on {
                out.push(AXES[i]);
                out.push('0');
            }
        }
        out
    }

    fn unlock(&self) -> &str {
        "$X"
    }

    fn home(&self) -> &str {
        "$H"
    }

    fn check_mode(&self) -> &str {
        "$C"
    }

    fn spindle(&self, rpm: Option<f64>) -> String {
        match rpm {
            Some(rpm) => {
                let mut out = String::from("M3");
                format_axis(&mut out, 'S', rpm);
                out
            }
            None => "M5".into(),
        }
    }

    fn spindle_max(&self, settings: &BTreeMap<u16, String>) -> Option<f64> {
        settings
            .get(&30)
            .and_then(|v| number(v))
            .filter(|v| *v > 0.0)
    }

    fn laser_mode(&self, settings: &BTreeMap<u16, String>) -> bool {
        settings.get(&32).is_some_and(|v| v.trim() == "1")
    }

    fn settings(&self) -> &str {
        "$$"
    }

    fn parser_state(&self) -> &str {
        "$G"
    }

    fn stop(&self) -> StopSequence {
        StopSequence::HoldThenReset
    }

    fn needs_sync(&self, line: &str) -> bool {
        let line = line.to_ascii_uppercase();
        if line.starts_with('$') {
            return !line.starts_with("$J=");
        }
        crate::gcode::parse(&line)
            .map(|b| b.has('G', 10.0) || b.has('G', 28.1) || b.has('G', 30.1))
            .unwrap_or(false)
    }

    fn check(&self, block: &Block) -> Vec<(Severity, String)> {
        let mut issues = Vec::new();
        for w in &block.words {
            if !LETTERS.contains(w.letter) {
                issues.push((
                    Severity::Error,
                    format!("word {} is not supported", w.letter),
                ));
            } else if w.letter == 'G' && !G_CODES.iter().any(|g| w.is('G', *g)) {
                issues.push((Severity::Error, format!("G{} is not supported", w.value)));
            } else if w.letter == 'M' && w.is('M', 6.0) {
                issues.push((Severity::Error, "tool change (M6) is not supported".into()));
            } else if w.letter == 'M' && !M_CODES.iter().any(|m| w.is('M', *m)) {
                issues.push((Severity::Error, format!("M{} is not supported", w.value)));
            }
        }
        if block.text.len() > self.max_line() {
            issues.push((
                Severity::Error,
                format!(
                    "line has {} characters, the controller takes {}",
                    block.text.len(),
                    self.max_line()
                ),
            ));
        }
        issues
    }

    fn rates(&self, settings: &BTreeMap<u16, String>) -> Rates {
        let mut rates = Rates::default();
        for (i, key) in [110, 111, 112].iter().enumerate() {
            if let Some(v) = settings.get(key).and_then(|v| number(v))
                && v > 0.0
            {
                rates.max_rate[i] = v;
            }
        }
        rates
    }

    fn error_text(&self, code: u16) -> &'static str {
        codes::error(code)
    }

    fn alarm_text(&self, code: u16) -> &'static str {
        codes::alarm(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(line: &str) -> Status {
        match Grbl11.parse(line) {
            Message::Status(s) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn spindle_state_uses_accessories_instead_of_programmed_speed() {
        for (fields, expected) in [
            ("FS:0,8000", None),
            ("FS:0,8000|Ov:100,100,100", Some(SpindleState::Off)),
            ("FS:0,0|Ov:100,100,100|A:S", Some(SpindleState::Clockwise)),
            ("A:FC|Ov:100,100,100", Some(SpindleState::Counterclockwise)),
            ("Ov:100,100,100|A:FM", Some(SpindleState::Off)),
        ] {
            assert_eq!(
                st(&format!("<Idle|MPos:0,0,0|{fields}>")).spindle_state,
                expected
            );
        }
    }

    #[test]
    fn status_mpos_with_wco() {
        let s = st("<Run|MPos:1.000,-2.500,3.000|Bf:15,128|FS:500,8000|WCO:0.000,1.000,-3.000>");
        assert_eq!(s.state, State::Run);
        assert_eq!(s.mpos, Some([1.0, -2.5, 3.0]));
        assert_eq!(s.wpos, None);
        assert_eq!(s.wco, Some([0.0, 1.0, -3.0]));
        assert_eq!(s.feed, Some(500.0));
        assert_eq!(s.spindle, Some(8000.0));
        assert_eq!((s.planner_free, s.rx_free), (Some(15), Some(128)));
    }

    #[test]
    fn status_wpos_without_wco() {
        let s = st("<Hold:1|WPos:0.000,0.000,1.500|F:300|Ov:120,100,90|Pn:XZP|Ln:42>");
        assert_eq!(s.state, State::Hold(1));
        assert_eq!(s.wpos, Some([0.0, 0.0, 1.5]));
        assert_eq!(s.mpos, None);
        assert_eq!(s.wco, None);
        assert_eq!(s.feed, Some(300.0));
        assert_eq!(
            s.overrides,
            Some(Overrides {
                feed: 120,
                rapid: 100,
                spindle: 90
            })
        );
        assert_eq!(s.pins, "XZP");
        assert_eq!(s.line, Some(42));
    }

    #[test]
    fn substates() {
        assert_eq!(st("<Hold:0|MPos:0,0,0>").state, State::Hold(0));
        assert_eq!(st("<Door:1|MPos:0,0,0>").state, State::Door(1));
        assert_eq!(st("<Hold|MPos:0,0,0>").state, State::Hold(0));
        assert!(State::Hold(0).is_still());
        assert!(!State::Hold(1).is_still());
        assert!(!State::Jog.is_still());
    }

    #[test]
    fn messages() {
        let g = Grbl11;
        assert_eq!(g.parse("ok"), Message::Ok);
        assert_eq!(g.parse("error:22"), Message::Error(22));
        assert_eq!(g.parse("ALARM:3"), Message::Alarm(3));
        assert_eq!(
            g.parse("[MSG:'$H'|'$X' to unlock]"),
            Message::Msg("'$H'|'$X' to unlock".into())
        );
        assert_eq!(
            g.parse("[GC:G0 G54 G17 G21 G90 G94 M5 M9 T0 F0 S0]"),
            Message::ParserState("G0 G54 G17 G21 G90 G94 M5 M9 T0 F0 S0".into())
        );
        assert_eq!(
            g.parse("[PRB:1.000,2.000,-3.500:1]"),
            Message::Probe {
                position: [1.0, 2.0, -3.5],
                hit: true
            }
        );
        assert_eq!(
            g.parse("$110=5000.000"),
            Message::Setting(110, "5000.000".into())
        );
        assert_eq!(
            g.parse("Grbl 1.1h ['$' for help]"),
            Message::Banner {
                name: "Grbl".into(),
                version: "1.1h".into()
            }
        );
        assert_eq!(
            g.parse("GrblHAL 1.1f ['$' or '$HELP' for help]"),
            Message::Banner {
                name: "GrblHAL".into(),
                version: "1.1f".into()
            }
        );
        assert_eq!(
            g.parse("[VER:1.1h.20190825:]"),
            Message::Feedback("VER:1.1h.20190825:".into())
        );
        assert_eq!(g.parse(""), Message::Other(String::new()));
    }

    #[test]
    fn commands() {
        let g = Grbl11;
        assert_eq!(g.jog([1.0, 0.0, 0.0], 500.0), "$J=G91G21X1F500");
        assert_eq!(g.jog([0.0, -0.01, 0.0], 100.0), "$J=G91G21Y-0.01F100");
        assert_eq!(g.jog([0.0, 0.0, 0.00001], 100.0), "$J=G91G21Z0F100");
        assert_eq!(
            g.jog_to([Some(0.0), Some(0.0), None], 1000.0),
            "$J=G90G21X0Y0F1000"
        );
        assert_eq!(g.set_zero([true, false, true]), "G10L20P0X0Z0");
        assert!(g.needs_sync("$$"));
        assert!(g.needs_sync("G10L20P0X0"));
        assert!(g.needs_sync("g28.1"));
        assert!(!g.needs_sync("$J=G91X1F100"));
        assert!(!g.needs_sync("G1X10F100"));
        assert!(!g.needs_sync("G4P1"));
    }

    #[test]
    fn check_rejects_unsupported() {
        let g = Grbl11;
        let issues = |l: &str| g.check(&crate::gcode::parse(l).unwrap());
        assert!(issues("G1 X1 Y2 F100").is_empty());
        assert!(issues("G38.2 Z-5 F10").is_empty());
        assert_eq!(issues("M6 T1").len(), 1);
        assert_eq!(issues("G41 D1").len(), 2);
        assert_eq!(issues("G1 A10").len(), 1);
        assert_eq!(issues(&format!("G1 X{}", "1".repeat(80))).len(), 1);
    }

    #[test]
    fn rates_from_settings() {
        let settings: BTreeMap<u16, String> = [(110, "5000.000"), (111, "4000"), (112, "x")]
            .into_iter()
            .map(|(k, v)| (k, v.to_string()))
            .collect();
        assert_eq!(Grbl11.rates(&settings).max_rate, [5000.0, 4000.0, 500.0]);
    }

    #[test]
    fn spindle_lines_and_limits() {
        assert_eq!(Grbl11.spindle(Some(8000.0)), "M3S8000");
        assert_eq!(Grbl11.spindle(Some(12.5)), "M3S12.5");
        assert_eq!(Grbl11.spindle(None), "M5");
        let settings: BTreeMap<u16, String> = [(30, "24000.000"), (32, "1")]
            .into_iter()
            .map(|(k, v)| (k, v.to_string()))
            .collect();
        assert_eq!(Grbl11.spindle_max(&settings), Some(24000.0));
        assert!(Grbl11.laser_mode(&settings));
        assert_eq!(Grbl11.spindle_max(&BTreeMap::new()), None);
        assert!(!Grbl11.laser_mode(&BTreeMap::new()));
    }

    #[test]
    fn texts() {
        assert_eq!(Grbl11.error_text(22), "feed rate is not set");
        assert!(Grbl11.alarm_text(1).contains("hard limit"));
        assert_eq!(Grbl11.alarm_text(99), "unknown alarm");
    }
}
