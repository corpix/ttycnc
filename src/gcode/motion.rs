use std::f64::consts::{FRAC_PI_2, TAU};

use super::modal::Plane;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub max_rate: [f64; 3],
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            max_rate: [500.0; 3],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Line {
        from: [f64; 3],
        to: [f64; 3],
        feed: Option<f64>,
    },
    Arc {
        from: [f64; 3],
        to: [f64; 3],
        center: [f64; 3],
        plane: Plane,
        clockwise: bool,
        feed: f64,
    },
    Dwell(f64),
}

impl Segment {
    pub fn length(&self) -> f64 {
        match *self {
            Self::Line { from, to, .. } => distance(from, to),
            Self::Arc {
                from,
                to,
                center,
                plane,
                clockwise,
                ..
            } => {
                let arc = Sweep::new(from, to, center, plane, clockwise);
                (arc.radius * arc.sweep).hypot(to[arc.n] - from[arc.n])
            }
            Self::Dwell(_) => 0.0,
        }
    }

    pub fn seconds(&self, rates: &Rates) -> f64 {
        let (from, to, feed) = match *self {
            Self::Dwell(s) => return s,
            Self::Line { from, to, feed } => (from, to, feed),
            Self::Arc { from, to, feed, .. } => (from, to, Some(feed)),
        };
        let length = self.length();
        if length == 0.0 {
            return 0.0;
        }
        let chord = distance(from, to);
        let mut rate = feed.unwrap_or(f64::INFINITY);
        if chord > 0.0 {
            for (i, max) in rates.max_rate.iter().enumerate() {
                let part = (to[i] - from[i]).abs() / chord;
                if part > 1e-9 {
                    rate = rate.min(max / part);
                }
            }
        }
        if !rate.is_finite() || rate <= 0.0 {
            rate = rates.max_rate.iter().copied().fold(f64::INFINITY, f64::min);
        }
        length / rate * 60.0
    }

    pub fn end(&self) -> Option<[f64; 3]> {
        match *self {
            Self::Line { to, .. } | Self::Arc { to, .. } => Some(to),
            Self::Dwell(_) => None,
        }
    }

    pub fn is_rapid(&self) -> bool {
        matches!(self, Self::Line { feed: None, .. })
    }

    pub fn points(&self, tolerance: f64, out: &mut Vec<[f64; 3]>) {
        match *self {
            Self::Line { to, .. } => out.push(to),
            Self::Arc {
                from,
                to,
                center,
                plane,
                clockwise,
                ..
            } => {
                let arc = Sweep::new(from, to, center, plane, clockwise);
                let step = if arc.radius > tolerance {
                    2.0 * (1.0 - tolerance / arc.radius).acos()
                } else {
                    FRAC_PI_2
                };
                let step = step.clamp(1e-3, 10f64.to_radians());
                let n = (arc.sweep / step).ceil().max(1.0) as usize;
                for i in 1..n {
                    let t = i as f64 / n as f64;
                    let angle = if clockwise {
                        arc.start - arc.sweep * t
                    } else {
                        arc.start + arc.sweep * t
                    };
                    let mut p = from;
                    p[arc.a] = center[arc.a] + arc.radius * angle.cos();
                    p[arc.b] = center[arc.b] + arc.radius * angle.sin();
                    p[arc.n] = from[arc.n] + (to[arc.n] - from[arc.n]) * t;
                    out.push(p);
                }
                out.push(to);
            }
            Self::Dwell(_) => {}
        }
    }

    pub fn extend(&self, bounds: &mut Bounds) {
        match *self {
            Self::Line { from, to, .. } => {
                bounds.add(from);
                bounds.add(to);
            }
            Self::Arc {
                from,
                to,
                center,
                plane,
                clockwise,
                ..
            } => {
                bounds.add(from);
                bounds.add(to);
                let arc = Sweep::new(from, to, center, plane, clockwise);
                let mut angle = 0.0;
                while angle < TAU {
                    if arc.contains(angle) {
                        let mut p = from;
                        p[arc.a] = center[arc.a] + arc.radius * angle.cos();
                        p[arc.b] = center[arc.b] + arc.radius * angle.sin();
                        bounds.add(p);
                    }
                    angle += FRAC_PI_2;
                }
            }
            Self::Dwell(_) => {}
        }
    }
}

struct Sweep {
    a: usize,
    b: usize,
    n: usize,
    radius: f64,
    start: f64,
    sweep: f64,
    clockwise: bool,
}

impl Sweep {
    fn new(from: [f64; 3], to: [f64; 3], center: [f64; 3], plane: Plane, clockwise: bool) -> Self {
        let (a, b, n) = plane.axes();
        let start = (from[b] - center[b]).atan2(from[a] - center[a]);
        let end = (to[b] - center[b]).atan2(to[a] - center[a]);
        let mut sweep = if clockwise { start - end } else { end - start };
        sweep = sweep.rem_euclid(TAU);
        if sweep < 1e-9 {
            sweep = TAU;
        }
        Self {
            a,
            b,
            n,
            radius: (from[a] - center[a]).hypot(from[b] - center[b]),
            start,
            sweep,
            clockwise,
        }
    }

    fn contains(&self, angle: f64) -> bool {
        let offset = if self.clockwise {
            self.start - angle
        } else {
            angle - self.start
        };
        offset.rem_euclid(TAU) <= self.sweep
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (b - a) * (b - a))
        .sum::<f64>()
        .sqrt()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        }
    }
}

impl Bounds {
    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }

    pub fn add(&mut self, p: [f64; 3]) {
        for (i, v) in p.into_iter().enumerate() {
            self.min[i] = self.min[i].min(v);
            self.max[i] = self.max[i].max(v);
        }
    }

    pub fn size(&self) -> [f64; 3] {
        if self.is_empty() {
            return [0.0; 3];
        }
        [0, 1, 2].map(|i| self.max[i] - self.min[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn line_time_uses_feed() {
        let s = Segment::Line {
            from: [0.0; 3],
            to: [10.0, 0.0, 0.0],
            feed: Some(600.0),
        };
        assert!(close(s.seconds(&Rates::default()), 10.0 / 500.0 * 60.0));
        let rates = Rates {
            max_rate: [1000.0; 3],
        };
        assert!(close(s.seconds(&rates), 1.0));
    }

    #[test]
    fn rapid_limited_by_slowest_axis() {
        let rates = Rates {
            max_rate: [1000.0, 1000.0, 100.0],
        };
        let s = Segment::Line {
            from: [0.0; 3],
            to: [0.0, 0.0, 10.0],
            feed: None,
        };
        assert!(close(s.seconds(&rates), 6.0));
    }

    #[test]
    fn half_circle_bounds_and_length() {
        let s = Segment::Arc {
            from: [-1.0, 0.0, 0.0],
            to: [1.0, 0.0, 0.0],
            center: [0.0; 3],
            plane: Plane::Xy,
            clockwise: true,
            feed: 100.0,
        };
        let mut b = Bounds::default();
        s.extend(&mut b);
        assert_eq!(b.min, [-1.0, 0.0, 0.0]);
        assert!(close(b.max[1], 1.0));
        assert!(close(s.length(), std::f64::consts::PI));

        let ccw = Segment::Arc {
            from: [-1.0, 0.0, 0.0],
            to: [1.0, 0.0, 0.0],
            center: [0.0; 3],
            plane: Plane::Xy,
            clockwise: false,
            feed: 100.0,
        };
        let mut b = Bounds::default();
        ccw.extend(&mut b);
        assert!(close(b.min[1], -1.0));
        assert!(close(b.max[1], 0.0));
    }

    #[test]
    fn arc_points_stay_on_the_circle() {
        let s = Segment::Arc {
            from: [-5.0, 0.0, 0.0],
            to: [5.0, 0.0, -1.0],
            center: [0.0; 3],
            plane: Plane::Xy,
            clockwise: true,
            feed: 100.0,
        };
        let mut points = Vec::new();
        s.points(0.01, &mut points);
        assert!(points.len() > 10);
        assert_eq!(*points.last().unwrap(), [5.0, 0.0, -1.0]);
        for p in &points {
            assert!((p[0].hypot(p[1]) - 5.0).abs() < 1e-9);
            assert!(p[1] >= -1e-9, "clockwise from -X goes through +Y: {p:?}");
        }
        for pair in points.windows(2) {
            let mid = [
                (pair[0][0] + pair[1][0]) / 2.0,
                (pair[0][1] + pair[1][1]) / 2.0,
            ];
            assert!(5.0 - mid[0].hypot(mid[1]) <= 0.01 + 1e-9);
        }
        let mut line = Vec::new();
        Segment::Line {
            from: [0.0; 3],
            to: [1.0, 2.0, 3.0],
            feed: None,
        }
        .points(0.01, &mut line);
        assert_eq!(line, vec![[1.0, 2.0, 3.0]]);
    }

    #[test]
    fn full_circle() {
        let s = Segment::Arc {
            from: [1.0, 0.0, 0.0],
            to: [1.0, 0.0, -1.0],
            center: [0.0; 3],
            plane: Plane::Xy,
            clockwise: false,
            feed: 100.0,
        };
        let mut b = Bounds::default();
        s.extend(&mut b);
        assert!(close(b.min[0], -1.0) && close(b.min[1], -1.0) && close(b.max[1], 1.0));
        assert!(close(s.length(), (TAU * TAU + 1.0).sqrt()));
    }
}
