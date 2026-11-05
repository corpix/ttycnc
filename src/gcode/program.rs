use std::fmt;

use super::lexer::{Block, parse};
use super::modal::Interpreter;
use super::motion::{Bounds, Rates};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub source: usize,
    pub severity: Severity,
    pub blocking: bool,
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.severity {
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        write!(f, "line {}: {kind}: {}", self.source, self.message)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jump,
    Rapid,
    Cut,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    pub pos: [f32; 3],
    pub line: u32,
    pub kind: Kind,
}

const CHORD: f64 = 0.01;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub source: usize,
    pub text: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Program {
    pub lines: Vec<Line>,
    pub bounds: Bounds,
    pub seconds: f64,
    pub end: [f64; 3],
    pub issues: Vec<Issue>,
    pub source_lines: usize,
    pub path: Vec<PathPoint>,
}

pub type Check<'a> = &'a dyn Fn(&Block) -> Vec<(Severity, String)>;

impl Program {
    pub fn parse(text: &str, rates: &Rates, check: Check<'_>) -> Self {
        Self::parse_with_validator(text, rates, check, &crate::validation::Validator::default())
    }

    pub fn parse_with_validator(
        text: &str,
        rates: &Rates,
        check: Check<'_>,
        validator: &crate::validation::Validator,
    ) -> Self {
        let mut program = Self::default();
        let mut interp = Interpreter::default();
        let mut broken = true;
        let mut points = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let source = index + 1;
            program.source_lines = source;
            let block = match parse(raw) {
                Ok(block) => block,
                Err(err) => {
                    program.issue(source, Severity::Error, err.to_string());
                    continue;
                }
            };
            if block.is_empty() {
                continue;
            }
            for finding in validator.block(&block, check) {
                program.issues.push(Issue {
                    source,
                    severity: finding.severity,
                    blocking: finding.blocking,
                    message: finding.message,
                });
            }
            let step = interp.apply(&block);
            for (severity, message) in step.notes {
                program.issue(source, severity, message);
            }
            let line = program.lines.len() as u32;
            for segment in &step.segments {
                program.seconds += segment.seconds(rates);
                if step.placed {
                    segment.extend(&mut program.bounds);
                    let kind = if segment.is_rapid() {
                        Kind::Rapid
                    } else {
                        Kind::Cut
                    };
                    points.clear();
                    segment.points(CHORD, &mut points);
                    if broken {
                        if let Some(end) = points.last() {
                            program.point(*end, line, Kind::Jump);
                            broken = false;
                        }
                        continue;
                    }
                    for p in &points {
                        program.point(*p, line, kind);
                    }
                }
            }
            if !step.placed {
                broken = true;
            }
            program.lines.push(Line {
                source,
                text: block.text,
                seconds: program.seconds,
            });
        }
        program.end = interp.position;
        for finding in validator.check(crate::validation::Input::Program(&program)) {
            program.issues.push(Issue {
                source: program.lines.first().map_or(1, |line| line.source),
                severity: finding.severity,
                blocking: finding.blocking,
                message: finding.message,
            });
        }
        program
    }

    fn point(&mut self, p: [f64; 3], line: u32, kind: Kind) {
        let pos = p.map(|v| v as f32);
        if let Some(last) = self.path.last()
            && last.pos == pos
            && (kind == Kind::Jump || last.kind == kind)
        {
            return;
        }
        self.path.push(PathPoint { pos, line, kind });
    }

    fn issue(&mut self, source: usize, severity: Severity, message: String) {
        self.issues.push(Issue {
            source,
            blocking: false,
            severity,
            message,
        });
    }

    pub fn blocking_issue(&self) -> Option<&Issue> {
        self.issues.iter().find(|issue| issue.blocking)
    }

    pub fn errors(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count()
    }

    pub fn seconds_after(&self, acked: usize) -> f64 {
        match acked.checked_sub(1).and_then(|i| self.lines.get(i)) {
            Some(line) => (self.seconds - line.seconds).max(0.0),
            None => self.seconds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &Block) -> Vec<(Severity, String)> {
        Vec::new()
    }

    #[test]
    fn square() {
        let text = "G21 G90\n(square)\n\nG0 Z2\nG1 Z-1 F300\nG1 X20 Y0 F600\nX20 Y20\nX0 Y20\nX0 Y0\nG0 Z2\nM2\n";
        let p = Program::parse(text, &Rates::default(), &none);
        assert_eq!(p.source_lines, 11);
        assert_eq!(p.lines.len(), 9);
        assert_eq!(p.lines[1].source, 4);
        assert_eq!(p.lines[2].text, "G1Z-1F300");
        assert_eq!(p.bounds.min, [0.0, 0.0, -1.0]);
        assert_eq!(p.bounds.max, [20.0, 20.0, 2.0]);
        assert_eq!(p.end, [0.0, 0.0, 2.0]);
        let expected =
            2.0 / 500.0 * 60.0 + 3.0 / 300.0 * 60.0 + 80.0 / 500.0 * 60.0 + 3.0 / 500.0 * 60.0;
        assert!((p.seconds - expected).abs() < 1e-9, "{}", p.seconds);
        assert_eq!(p.issues.len(), 1);
        assert_eq!(p.issues[0].severity, Severity::Warning);
        assert_eq!(p.seconds_after(0), p.seconds);
        assert_eq!(p.seconds_after(9), 0.0);
    }

    #[test]
    fn path_of_the_square() {
        let text = "G21 G90\nG0 Z2\nG1 Z-1 F300\nG1 X20\nY20\nG0 Z2\n";
        let p = Program::parse(text, &Rates::default(), &none);
        let path: Vec<_> = p
            .path
            .iter()
            .map(|pt| (pt.pos.map(|v| v as i32), pt.line, pt.kind))
            .collect();
        assert_eq!(
            path,
            vec![
                ([0, 0, 2], 1, Kind::Jump),
                ([0, 0, -1], 2, Kind::Cut),
                ([20, 0, -1], 3, Kind::Cut),
                ([20, 20, -1], 4, Kind::Cut),
                ([20, 20, 2], 5, Kind::Rapid),
            ]
        );
    }

    #[test]
    fn moves_from_unknown_positions_are_not_drawn() {
        let text = "G1 X1 F100\nX1.5\nG53 G0 Z-5\nG1 X2\nX3\nG28\nG1 Y3\nX4\n";
        let p = Program::parse(text, &Rates::default(), &none);
        let kinds: Vec<_> = p.path.iter().map(|pt| (pt.line, pt.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                (0, Kind::Jump),
                (1, Kind::Cut),
                (3, Kind::Jump),
                (4, Kind::Cut),
                (6, Kind::Jump),
                (7, Kind::Cut),
            ]
        );
        assert_eq!(p.path[2].pos, [2.0, 0.0, -5.0]);
    }

    #[test]
    fn arcs_become_chords() {
        let p = Program::parse("G0 X-5\nG2 X5 R5 F100\n", &Rates::default(), &none);
        let cut: Vec<_> = p.path.iter().filter(|pt| pt.kind == Kind::Cut).collect();
        assert!(cut.len() > 10);
        assert!(cut.iter().all(|pt| pt.line == 1));
        assert_eq!(cut.last().unwrap().pos, [5.0, 0.0, 0.0]);
    }

    #[test]
    fn issues_carry_source_lines() {
        let check = |b: &Block| {
            if b.has('M', 6.0) {
                vec![(Severity::Error, "tool change is not supported".into())]
            } else {
                Vec::new()
            }
        };
        let p = Program::parse("G0 X1\nM6 T2\nG1 X(\nG1 X2\n", &Rates::default(), &check);
        let found: Vec<_> = p.issues.iter().map(|i| (i.source, i.severity)).collect();
        assert_eq!(
            found,
            vec![
                (2, Severity::Error),
                (3, Severity::Error),
                (4, Severity::Error),
                (1, Severity::Warning)
            ]
        );
        assert_eq!(p.errors(), 3);
        assert_eq!(p.lines.len(), 3);
    }
}
