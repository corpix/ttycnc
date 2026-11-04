use super::lexer::Block;
use super::motion::Segment;
use super::program::Severity;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Rapid,
    Linear,
    ArcCw,
    ArcCcw,
    Probe,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distance {
    Absolute,
    Incremental,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    Mm,
    Inch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plane {
    Xy,
    Zx,
    Yz,
}

impl Plane {
    pub fn axes(self) -> (usize, usize, usize) {
        match self {
            Self::Xy => (0, 1, 2),
            Self::Zx => (2, 0, 1),
            Self::Yz => (1, 2, 0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Modal {
    pub motion: Motion,
    pub distance: Distance,
    pub units: Units,
    pub plane: Plane,
    pub wcs: u8,
    pub feed: f64,
    pub inverse_time: bool,
}

impl Default for Modal {
    fn default() -> Self {
        Self {
            motion: Motion::Rapid,
            distance: Distance::Absolute,
            units: Units::Mm,
            plane: Plane::Xy,
            wcs: 54,
            feed: 0.0,
            inverse_time: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Interpreter {
    pub modal: Modal,
    pub position: [f64; 3],
}

#[derive(Debug, Default)]
pub struct Step {
    pub segments: Vec<Segment>,
    pub notes: Vec<(Severity, String)>,
    pub placed: bool,
}

const AXES: [char; 3] = ['X', 'Y', 'Z'];

impl Interpreter {
    pub fn apply(&mut self, block: &Block) -> Step {
        let mut step = Step {
            placed: true,
            ..Step::default()
        };
        let scale = |m: &Modal| if m.units == Units::Inch { 25.4 } else { 1.0 };
        let mut non_modal = None;
        for g in block.codes('G') {
            let code = (g * 10.0).round() as i64;
            match code {
                0 => self.modal.motion = Motion::Rapid,
                10 => self.modal.motion = Motion::Linear,
                20 => self.modal.motion = Motion::ArcCw,
                30 => self.modal.motion = Motion::ArcCcw,
                382..=385 => self.modal.motion = Motion::Probe,
                800 => self.modal.motion = Motion::Cancel,
                170 => self.modal.plane = Plane::Xy,
                180 => self.modal.plane = Plane::Zx,
                190 => self.modal.plane = Plane::Yz,
                200 => self.modal.units = Units::Inch,
                210 => self.modal.units = Units::Mm,
                900 => self.modal.distance = Distance::Absolute,
                910 => self.modal.distance = Distance::Incremental,
                930 => self.modal.inverse_time = true,
                940 => self.modal.inverse_time = false,
                540 | 550 | 560 | 570 | 580 | 590 => {
                    self.modal.wcs = (code / 10) as u8;
                    step.notes.push((
                        Severity::Warning,
                        format!("switches to G{}; bounds assume one offset", code / 10),
                    ));
                }
                40 | 100 | 280 | 300 | 530 | 920 => non_modal = Some(code),
                _ => {}
            }
        }
        if let Some(f) = block.get('F') {
            self.modal.feed = if self.modal.inverse_time {
                f
            } else {
                f * scale(&self.modal)
            };
        }
        if self.modal.inverse_time {
            step.notes.push((
                Severity::Warning,
                "inverse time feed; time estimate is rough".into(),
            ));
        }

        let words: [Option<f64>; 3] = AXES.map(|a| block.get(a).map(|v| v * scale(&self.modal)));
        let has_axes = words.iter().any(Option::is_some);
        match non_modal {
            Some(40) => {
                step.segments
                    .push(Segment::Dwell(block.get('P').unwrap_or(0.0)));
                return step;
            }
            Some(100) => {
                step.notes.push((
                    Severity::Warning,
                    "changes a work offset; bounds after it may be off".into(),
                ));
                return step;
            }
            Some(920) => {
                step.notes.push((
                    Severity::Warning,
                    "G92 shifts coordinates; bounds after it may be off".into(),
                ));
                for (i, w) in words.iter().enumerate() {
                    if let Some(v) = w {
                        self.position[i] = *v;
                    }
                }
                return step;
            }
            Some(g @ (280 | 300)) => {
                step.notes.push((
                    Severity::Warning,
                    format!("G{} goes to a stored position; not in bounds", g / 10),
                ));
                step.placed = false;
                return step;
            }
            Some(_) => {
                step.notes.push((
                    Severity::Warning,
                    "G53 moves in machine coordinates; not in bounds".into(),
                ));
                for (i, w) in words.iter().enumerate() {
                    if let Some(v) = w {
                        self.position[i] = *v;
                    }
                }
                step.placed = false;
                return step;
            }
            None => {}
        }
        let full_circle = matches!(self.modal.motion, Motion::ArcCw | Motion::ArcCcw)
            && ['I', 'J', 'K'].iter().any(|&c| block.get(c).is_some());
        if !has_axes && !full_circle {
            return step;
        }

        let from = self.position;
        let mut to = from;
        for (i, w) in words.iter().enumerate() {
            if let Some(v) = w {
                to[i] = match self.modal.distance {
                    Distance::Absolute => *v,
                    Distance::Incremental => from[i] + v,
                };
            }
        }
        let feed = (self.modal.feed > 0.0).then_some(self.modal.feed);
        let segment = match self.modal.motion {
            Motion::Rapid => Some(Segment::Line {
                from,
                to,
                feed: None,
            }),
            Motion::Linear | Motion::Probe => {
                if feed.is_none() {
                    step.notes
                        .push((Severity::Error, "feed move with no feed rate set".into()));
                }
                if self.modal.motion == Motion::Probe {
                    step.notes.push((
                        Severity::Warning,
                        "probe move; position after it is not known".into(),
                    ));
                }
                Some(Segment::Line { from, to, feed })
            }
            Motion::ArcCw | Motion::ArcCcw => {
                if feed.is_none() {
                    step.notes
                        .push((Severity::Error, "arc with no feed rate set".into()));
                }
                let clockwise = self.modal.motion == Motion::ArcCw;
                match self.arc_center(block, from, to, clockwise) {
                    Ok(center) => Some(Segment::Arc {
                        from,
                        to,
                        center,
                        plane: self.modal.plane,
                        clockwise,
                        feed: feed.unwrap_or(0.0),
                    }),
                    Err(message) => {
                        step.notes.push((Severity::Error, message));
                        Some(Segment::Line { from, to, feed })
                    }
                }
            }
            Motion::Cancel => {
                step.notes
                    .push((Severity::Error, "axis words with no motion mode".into()));
                None
            }
        };
        if let Some(segment) = segment {
            step.segments.push(segment);
        }
        self.position = to;
        step
    }

    fn arc_center(
        &self,
        block: &Block,
        from: [f64; 3],
        to: [f64; 3],
        clockwise: bool,
    ) -> Result<[f64; 3], String> {
        let scale = if self.modal.units == Units::Inch {
            25.4
        } else {
            1.0
        };
        let (a, b, _) = self.modal.plane.axes();
        let offsets = ['I', 'J', 'K'];
        if let Some(r) = block.get('R') {
            let r = r * scale;
            let dx = to[a] - from[a];
            let dy = to[b] - from[b];
            let chord = dx.hypot(dy);
            if chord == 0.0 {
                return Err("R arc with the same start and end".into());
            }
            let h2 = r * r - chord * chord / 4.0;
            if h2 < -1e-6 * r.abs().max(1.0) {
                return Err("R arc radius is too small for its end point".into());
            }
            let mut h = h2.max(0.0).sqrt() / chord;
            if clockwise {
                h = -h;
            }
            if r < 0.0 {
                h = -h;
            }
            let mut center = from;
            center[a] = from[a] + dx / 2.0 - h * dy;
            center[b] = from[b] + dy / 2.0 + h * dx;
            return Ok(center);
        }
        let oa = block.get(offsets[a]).map(|v| v * scale);
        let ob = block.get(offsets[b]).map(|v| v * scale);
        if oa.is_none() && ob.is_none() {
            return Err("arc with no center offset or radius".into());
        }
        let mut center = from;
        center[a] += oa.unwrap_or(0.0);
        center[b] += ob.unwrap_or(0.0);
        let r0 = (from[a] - center[a]).hypot(from[b] - center[b]);
        let r1 = (to[a] - center[a]).hypot(to[b] - center[b]);
        if (r0 - r1).abs() > 0.005 && (r0 - r1).abs() > 0.001 * r0 {
            return Err(format!("arc end is not on the circle ({r0:.3} vs {r1:.3})"));
        }
        Ok(center)
    }
}

#[cfg(test)]
mod tests {
    use super::super::lexer::parse;
    use super::*;

    fn run(lines: &[&str]) -> (Interpreter, Vec<Step>) {
        let mut interp = Interpreter::default();
        let steps = lines
            .iter()
            .map(|l| interp.apply(&parse(l).unwrap()))
            .collect();
        (interp, steps)
    }

    #[test]
    fn modal_state() {
        let (i, _) = run(&["G20 G91 G18 G55 F10", "G93"]);
        assert_eq!(i.modal.units, Units::Inch);
        assert_eq!(i.modal.distance, Distance::Incremental);
        assert_eq!(i.modal.plane, Plane::Zx);
        assert_eq!(i.modal.wcs, 55);
        assert!((i.modal.feed - 254.0).abs() < 1e-9);
        assert!(i.modal.inverse_time);
    }

    #[test]
    fn absolute_incremental_and_inches() {
        let (i, _) = run(&["G0 X10 Y5", "G91 X1 Y1", "G20 X1"]);
        assert_eq!(i.position, [36.4, 6.0, 0.0]);
    }

    #[test]
    fn motion_mode_is_modal() {
        let (i, steps) = run(&["G1 X1 F100", "X2", "Y3"]);
        assert_eq!(i.position, [2.0, 3.0, 0.0]);
        assert!(matches!(
            steps[2].segments[0],
            Segment::Line {
                feed: Some(100.0),
                ..
            }
        ));
    }

    #[test]
    fn feed_missing_is_an_error() {
        let (_, steps) = run(&["G1 X1"]);
        assert_eq!(steps[0].notes[0].0, Severity::Error);
    }

    #[test]
    fn arc_by_radius_matches_offsets() {
        let (_, a) = run(&["G0 X0 Y0", "G2 X10 Y0 R5 F100"]);
        let (_, b) = run(&["G0 X0 Y0", "G2 X10 Y0 I5 J0 F100"]);
        let ca = match a[1].segments[0] {
            Segment::Arc { center, .. } => center,
            _ => panic!(),
        };
        let cb = match b[1].segments[0] {
            Segment::Arc { center, .. } => center,
            _ => panic!(),
        };
        assert!((ca[0] - cb[0]).abs() < 1e-9 && (ca[1] - cb[1]).abs() < 1e-9);
    }

    #[test]
    fn arc_errors() {
        let (_, s) = run(&["G2 X10 F100"]);
        assert_eq!(s[0].notes[0].0, Severity::Error);
        let (_, s) = run(&["G2 X10 Y0 I1 F100"]);
        assert_eq!(s[0].notes[0].0, Severity::Error);
    }

    #[test]
    fn dwell_and_unplaced_moves() {
        let (i, s) = run(&["G4 P1.5", "G53 G0 Z-1", "G28"]);
        assert_eq!(s[0].segments, vec![Segment::Dwell(1.5)]);
        assert!(!s[1].placed && !s[2].placed);
        assert_eq!(i.position[2], -1.0);
    }
}
