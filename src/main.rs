use std::path::PathBuf;
use std::process::ExitCode;

use ttycnc::config::{self, Config};

const USAGE: &str =
    "usage: ttycnc [--port PATH] [--dir DIR] [--config FILE] [--windowed] [--version]";

fn main() -> ExitCode {
    let mut options = ttycnc::ui::gl::Options::default();
    let mut port = None;
    let mut dir = None;
    let mut config_path = config::default_path();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        let parsed = match arg.as_str() {
            "--version" => {
                println!("ttycnc {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--windowed" => {
                options.fullscreen = false;
                Ok(())
            }
            "--port" => value("--port").map(|v| port = Some(v)),
            "--dir" => value("--dir").map(|v| dir = Some(PathBuf::from(v))),
            "--config" => value("--config").map(|v| config_path = PathBuf::from(v)),
            other => Err(format!("unknown argument {other}")),
        };
        if let Err(e) = parsed {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    ttycnc::log::init();
    let mut config = match Config::load(&config_path) {
        Ok(c) => c,
        Err(e) => {
            log::warn!("{e}; using defaults");
            Config::default()
        }
    };
    if port.is_some() {
        config.port = port;
    }
    if let Some(dir) = dir {
        config.directory = dir;
    }
    match ttycnc::ui::gl::run(options, move |ctx| {
        ttycnc::ui::App::new(ctx, config, config_path)
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            log::error!("{err}");
            ExitCode::FAILURE
        }
    }
}
