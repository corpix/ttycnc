use super::{Finding, Input, Rule};
use crate::gcode::{Severity, parse};

pub struct SpindleStart;

impl Rule for SpindleStart {
    fn check(&self, input: Input<'_>) -> Vec<Finding> {
        let Input::Program(program) = input else {
            return Vec::new();
        };
        if program.lines.is_empty() {
            return Vec::new();
        }
        for line in &program.lines {
            let Ok(block) = parse(&line.text) else {
                continue;
            };
            if block.has('M', 3.0) || block.has('M', 4.0) {
                return Vec::new();
            }
            if block.has('M', 2.0) || block.has('M', 30.0) {
                break;
            }
        }
        vec![Finding::advisory(
            Severity::Warning,
            "no spindle start; add M3/M4 with an S speed or start the spindle manually",
        )]
    }
}

#[cfg(test)]
mod tests {
    use crate::gcode::{Program, Rates, Severity};
    use crate::validation::{Input, Validator};

    #[test]
    fn warns_when_no_spindle_start_is_executed() {
        for (text, warning) in [
            ("G21\nG1 X1 F100", true),
            ("(M3)\nS8000 ; M4\nM5", true),
            ("M30\nM3 S8000", true),
            ("M2\nM4 S8000", true),
            ("g21\nm03 s8000\nM5", false),
            ("M4 S8000\nM30", false),
            ("(empty)\n; M3", false),
        ] {
            let p = Program::parse(text, &Rates::default(), &|_| Vec::new());
            let found = Validator::default().check(Input::Program(&p));
            assert_eq!(!found.is_empty(), warning, "{text}");
            if warning {
                assert_eq!(found[0].severity, Severity::Warning);
                assert!(!found[0].blocking);
                assert!(p.issues.iter().any(|i| i.message == found[0].message));
                assert!(Validator::default().program(&p).is_none());
            }
        }
        assert!(Validator::default().command("G1 X1 F100").is_empty());
    }
}
