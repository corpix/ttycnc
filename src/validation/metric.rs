use super::{Finding, Input, Rule};

pub struct MetricOnly;

impl Rule for MetricOnly {
    fn check(&self, input: Input<'_>) -> Vec<Finding> {
        let error = match input {
            Input::Block(block) if block.has('G', 20.0) => {
                Some("only metric units are supported; convert inch G-code to G21 millimetres")
            }
            Input::Command(line) => line.split_once('=').and_then(|(key, value)| {
                let key = key.split_whitespace().collect::<String>();
                let setting = key
                    .trim()
                    .strip_prefix('$')
                    .and_then(|k| k.trim().parse::<u16>().ok());
                (setting == Some(13) && value.trim().parse::<f64>().ok() != Some(0.0)).then_some(
                    "only metric units are supported; $13 must be 0 for millimetre reports",
                )
            }),
            Input::Controller {
                settings,
                parser_state,
            } => {
                if settings.get(&13).and_then(|s| s.parse::<f64>().ok()) != Some(0.0) {
                    Some(
                        "Only metric units are supported: configure $13=0 for millimetre reports and reconnect.",
                    )
                } else if !parser_state
                    .and_then(|s| crate::gcode::parse(s).ok())
                    .is_some_and(|b| b.has('G', 21.0) && !b.has('G', 20.0))
                {
                    Some(
                        "Only metric units are supported: configure G21 mode (including startup blocks) and reconnect.",
                    )
                } else {
                    None
                }
            }
            _ => None,
        };
        error.map(Finding::reject).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::Validator;

    #[test]
    fn blocks_inches_in_gcode_jogs_startup_blocks_and_settings() {
        let validator = Validator::default();
        for line in [
            "G20",
            "g020.0 G1 X1",
            "G21 G20",
            "$J=G20G91X1F10",
            "$N0=G20",
            "$13=1",
            "$013 = 1.0",
            "$ J = G20G91X1F10",
            "$N 0=G20",
            "$1 3=1",
        ] {
            assert!(
                validator
                    .command(line)
                    .iter()
                    .any(|f| f.blocking && f.message.contains("only metric")),
                "{line}"
            );
        }
        for line in [
            "G21 G1 X1 F100",
            "G0 X20",
            "G21 (G20)",
            "; G20",
            "$13=0",
            "$J=G21G91X1F100",
        ] {
            assert!(validator.command(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn requires_verified_metric_controller_reports_and_parser_state() {
        let validator = Validator::default();
        for (report, parser, valid) in [
            ("0", Some("G21 G90"), true),
            ("1", Some("G21"), false),
            ("0", Some("G20"), false),
            ("0", None, false),
            ("?", Some("G21"), false),
        ] {
            let settings = [(13, report.to_string())].into_iter().collect();
            assert_eq!(
                validator
                    .check(Input::Controller {
                        settings: &settings,
                        parser_state: parser
                    })
                    .is_empty(),
                valid
            );
        }
    }
}
