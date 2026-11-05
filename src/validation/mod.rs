mod metric;
mod spindle;

use std::collections::BTreeMap;

use crate::gcode::{Block, Issue, Program, Severity, parse};

pub use metric::MetricOnly;
pub use spindle::SpindleStart;

#[derive(Clone, Copy)]
pub enum Input<'a> {
    Block(&'a Block),
    Command(&'a str),
    Program(&'a Program),
    Controller {
        settings: &'a BTreeMap<u16, String>,
        parser_state: Option<&'a str>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub severity: Severity,
    pub blocking: bool,
    pub message: String,
}

impl Finding {
    pub fn reject(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            blocking: true,
            message: message.into(),
        }
    }

    pub fn advisory(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            blocking: false,
            message: message.into(),
        }
    }
}

pub trait Rule: Send {
    fn check(&self, input: Input<'_>) -> Vec<Finding>;
}

pub struct Validator {
    rules: Vec<Box<dyn Rule>>,
}

impl Default for Validator {
    fn default() -> Self {
        Self {
            rules: vec![
                Box::new(SingleLine),
                Box::new(MetricOnly),
                Box::new(SpindleStart),
            ],
        }
    }
}

impl Validator {
    pub fn add(&mut self, rule: impl Rule + 'static) {
        self.rules.push(Box::new(rule));
    }

    pub fn check(&self, input: Input<'_>) -> Vec<Finding> {
        self.rules
            .iter()
            .flat_map(|rule| rule.check(input))
            .collect()
    }

    pub fn block(&self, block: &Block, dialect: crate::gcode::Check<'_>) -> Vec<Finding> {
        dialect(block)
            .into_iter()
            .map(|(severity, message)| Finding::advisory(severity, message))
            .chain(self.check(Input::Block(block)))
            .collect()
    }

    pub fn command(&self, line: &str) -> Vec<Finding> {
        let mut found = self.check(Input::Command(line));
        let upper = line.trim().to_ascii_uppercase();
        let code = if let Some((key, value)) = upper.split_once('=') {
            let key = key.split_whitespace().collect::<String>();
            if key.trim() == "$J"
                || key
                    .trim()
                    .strip_prefix("$N")
                    .is_some_and(|n| n.parse::<u8>().is_ok())
            {
                Some(value)
            } else if upper.starts_with('$') {
                None
            } else {
                Some(upper.as_str())
            }
        } else if upper.starts_with('$') {
            None
        } else {
            Some(upper.as_str())
        };
        if let Some(code) = code {
            match parse(code) {
                Ok(block) => found.extend(self.check(Input::Block(&block))),
                Err(error) => found.push(Finding::reject(error.to_string())),
            }
        }
        found
    }

    pub fn program(&self, program: &Program) -> Option<Issue> {
        if let Some(issue) = program.blocking_issue() {
            return Some(issue.clone());
        }
        if let Some(f) = self
            .check(Input::Program(program))
            .into_iter()
            .find(|f| f.blocking)
        {
            return Some(Issue {
                source: program.lines.first().map_or(1, |line| line.source),
                severity: f.severity,
                blocking: f.blocking,
                message: f.message,
            });
        }
        program.lines.iter().find_map(|line| {
            self.command(&line.text)
                .into_iter()
                .find(|f| f.blocking)
                .map(|f| Issue {
                    source: line.source,
                    severity: f.severity,
                    blocking: f.blocking,
                    message: f.message,
                })
        })
    }
}

struct SingleLine;

impl Rule for SingleLine {
    fn check(&self, input: Input<'_>) -> Vec<Finding> {
        match input {
            Input::Command(line) if line.chars().any(|c| c.is_ascii_control() && c != '\t') => {
                vec![Finding::reject(
                    "send one G-code line without control characters",
                )]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcode::Rates;

    struct NoSpindle;
    impl Rule for NoSpindle {
        fn check(&self, input: Input<'_>) -> Vec<Finding> {
            match input {
                Input::Block(block) if block.has('M', 3.0) => {
                    vec![Finding::reject("spindle disabled")]
                }
                _ => Vec::new(),
            }
        }
    }

    #[test]
    fn custom_rules_share_the_command_and_program_pipeline() {
        let mut validator = Validator::default();
        validator.add(NoSpindle);
        assert!(validator.command("M3")[0].blocking);
        let program = Program::parse_with_validator(
            "G21\nM3",
            &Rates::default(),
            &|_| Vec::new(),
            &validator,
        );
        let issue = program.blocking_issue().unwrap();
        assert_eq!(issue.source, 2);
        assert_eq!(issue.message, "spindle disabled");
        assert_eq!(validator.program(&program).as_ref(), Some(issue));
        let advisory = validator.block(&parse("G21").unwrap(), &|_| {
            vec![(Severity::Error, "controller may reject this".into())]
        });
        assert!(!advisory[0].blocking);
        assert!(
            Validator::default()
                .command("$X\nG20")
                .iter()
                .any(|f| f.blocking)
        );
    }
}
