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
}

pub type Check<'a> = &'a dyn Fn(&Block) -> Vec<(Severity, String)>;

impl Program {
    pub fn parse(text: &str, rates: &Rates, check: Check<'_>) -> Self {
        let mut program = Self::default();
        let mut interp = Interpreter::default();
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
            for (severity, message) in check(&block) {
                program.issue(source, severity, message);
            }
            let step = interp.apply(&block);
            for (severity, message) in step.notes {
                program.issue(source, severity, message);
            }
            for segment in &step.segments {
                if step.placed {
                    segment.extend(&mut program.bounds);
                }
                program.seconds += segment.seconds(rates);
            }
            program.lines.push(Line {
                source,
                text: block.text,
                seconds: program.seconds,
            });
        }
        program.end = interp.position;
        program
    }

    fn issue(&mut self, source: usize, severity: Severity, message: String) {
        self.issues.push(Issue {
            source,
            severity,
            message,
        });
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
        assert!(p.issues.is_empty());
        assert_eq!(p.seconds_after(0), p.seconds);
        assert_eq!(p.seconds_after(9), 0.0);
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
                (4, Severity::Error)
            ]
        );
        assert_eq!(p.errors(), 3);
        assert_eq!(p.lines.len(), 3);
    }
}
