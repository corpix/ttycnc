use std::f64::consts::TAU;

use super::get;

const ANGULAR_EPSILON: f64 = 5e-7;

pub(super) struct ArcMove {
    from: [f64; 3],
    target: [f64; 3],
    axes: [usize; 3],
    offset: [f64; 2],
    travel: f64,
    segments: usize,
    next: usize,
}

impl ArcMove {
    pub(super) fn new(
        from: [f64; 3],
        target: [f64; 3],
        words: &[(char, f64)],
        axes: [usize; 3],
        clockwise: bool,
        scale: f64,
        tolerance: f64,
    ) -> Result<Self, u16> {
        let [a, b, _] = axes;
        if [a, b]
            .iter()
            .all(|&axis| get(words, ['X', 'Y', 'Z'][axis]).is_none())
        {
            return Err(32);
        }

        let dx = target[a] - from[a];
        let dy = target[b] - from[b];
        let ijk = ['I', 'J', 'K'].map(|letter| get(words, letter));
        let offset = if let Some(r) = get(words, 'R') {
            if ijk.iter().any(Option::is_some) {
                return Err(36);
            }
            let r = r * scale;
            let chord = dx.hypot(dy);
            if chord == 0.0 {
                return Err(33);
            }
            let height_squared = r * r - chord * chord / 4.0;
            if height_squared < 0.0 {
                return Err(34);
            }
            let side = if clockwise ^ (r < 0.0) { -1.0 } else { 1.0 };
            let h = side * height_squared.sqrt() / chord;
            [dx / 2.0 - h * dy, dy / 2.0 + h * dx]
        } else {
            if ijk[a].is_none() && ijk[b].is_none() {
                return Err(35);
            }
            [ijk[a].unwrap_or(0.0) * scale, ijk[b].unwrap_or(0.0) * scale]
        };
        let [i, j] = offset;
        let radius = i.hypot(j);
        let radius_error = (radius - (dx - i).hypot(dy - j)).abs();
        if radius_error > 0.005 && (radius_error > 0.5 || radius_error > 0.001 * radius) {
            return Err(33);
        }

        let mut travel = (j * dx - i * dy).atan2(radius * radius - i * dx - j * dy);
        if clockwise && travel >= -ANGULAR_EPSILON {
            travel -= TAU;
        } else if !clockwise && travel <= ANGULAR_EPSILON {
            travel += TAU;
        }
        if let Some(turns) = get(words, 'P') {
            if turns.fract() != 0.0 {
                return Err(23);
            }
            if turns < 1.0 || turns > f64::from(u32::MAX) {
                return Err(39);
            }
            travel += travel.signum() * (turns - 1.0) * TAU;
        }

        // Match grblHAL's chord count using the simulated controller's $12 setting.
        let segments = if 2.0 * radius > tolerance {
            (0.5 * (travel * radius).abs() / (tolerance * (2.0 * radius - tolerance)).sqrt())
                as usize
        } else {
            0
        };
        Ok(Self {
            from,
            target,
            axes,
            offset,
            travel,
            segments: segments.max(1),
            next: 1,
        })
    }

    pub(super) fn next_target(&mut self) -> ([f64; 3], bool) {
        if self.next == self.segments {
            return (self.target, true);
        }
        let fraction = self.next as f64 / self.segments as f64;
        self.next += 1;
        let [a, b, linear] = self.axes;
        let [i, j] = self.offset;
        let (sin, cos) = (self.travel * fraction).sin_cos();
        let mut target = self.from;
        target[a] += i - i * cos + j * sin;
        target[b] += j - i * sin - j * cos;
        target[linear] += (self.target[linear] - self.from[linear]) * fraction;
        (target, false)
    }
}
