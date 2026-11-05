use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub port: Option<String>,
    pub steps: Vec<f64>,
    pub feed: f64,
    pub z_feed: f64,
    pub spindle_rpm: f64,
    pub directory: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: None,
            steps: vec![0.01, 0.1, 1.0, 10.0, 100.0],
            feed: 1000.0,
            z_feed: 300.0,
            spindle_rpm: 10000.0,
            directory: std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/")),
        }
    }
}

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ttycnc").join("ttycnc.conf")
}

pub fn parse_steps(text: &str) -> Result<Vec<f64>, String> {
    let steps: Vec<f64> = text
        .split([',', ' '])
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0 && v.is_finite())
                .ok_or_else(|| format!("bad step size {s:?}"))
        })
        .collect::<Result<_, _>>()?;
    if steps.is_empty() || steps.len() > 9 {
        return Err("give between 1 and 9 step sizes".into());
    }
    Ok(steps)
}

fn positive(key: &str, value: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|v| *v > 0.0 && v.is_finite())
        .ok_or_else(|| format!("{key} must be a positive number"))
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config = Self::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected key = value", n + 1))?;
            let (key, value) = (key.trim(), value.trim());
            let wrap = |e: String| format!("line {}: {e}", n + 1);
            match key {
                "port" => config.port = (!value.is_empty()).then(|| value.to_string()),
                "steps" => config.steps = parse_steps(value).map_err(wrap)?,
                "feed" => config.feed = positive(key, value).map_err(wrap)?,
                "z_feed" => config.z_feed = positive(key, value).map_err(wrap)?,
                "spindle_rpm" => config.spindle_rpm = positive(key, value).map_err(wrap)?,
                "directory" => config.directory = PathBuf::from(value),
                _ => return Err(wrap(format!("unknown key {key:?}"))),
            }
        }
        Ok(config)
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "port = {}", self.port.as_deref().unwrap_or(""));
        let steps: Vec<String> = self.steps.iter().map(|s| s.to_string()).collect();
        let _ = writeln!(out, "steps = {}", steps.join(", "));
        let _ = writeln!(out, "feed = {}", self.feed);
        let _ = writeln!(out, "z_feed = {}", self.z_feed);
        let _ = writeln!(out, "spindle_rpm = {}", self.spindle_rpm);
        let _ = writeln!(out, "directory = {}", self.directory.display());
        out
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.render())?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let config = Config {
            port: Some("/dev/ttyUSB0".into()),
            steps: vec![0.05, 0.5, 5.0],
            feed: 1200.0,
            z_feed: 250.0,
            spindle_rpm: 18000.0,
            directory: PathBuf::from("/home/user/gcode"),
        };
        assert_eq!(Config::parse(&config.render()), Ok(config));
    }

    #[test]
    fn defaults_and_comments() {
        let c = Config::parse("# empty\n\nport =\n").unwrap();
        assert_eq!(c.port, None);
        assert_eq!(c.steps, Config::default().steps);
    }

    #[test]
    fn errors_name_the_line() {
        assert_eq!(
            Config::parse("feed = 100\nfeed = -1"),
            Err("line 2: feed must be a positive number".into())
        );
        assert!(
            Config::parse("colour = red")
                .unwrap_err()
                .contains("unknown key")
        );
        assert!(parse_steps("1, x").is_err());
        assert_eq!(parse_steps("0.1 1, 10"), Ok(vec![0.1, 1.0, 10.0]));
    }
}
