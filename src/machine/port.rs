use std::fmt;
use std::io::{self, Read, Write};
use std::time::Duration;

use crate::sim;

pub const BAUD: u32 = 115_200;
pub const SIM: &str = "Simulator";

pub trait Port: Read + Write + Send {}

impl<T: Read + Write + Send> Port for T {}

pub struct Device(pub Box<dyn Port>);

impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Device")
    }
}

pub fn candidates() -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir("/dev")
        .map(|dir| {
            dir.filter_map(Result::ok)
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with("ttyUSB") || n.starts_with("ttyACM"))
                .map(|n| format!("/dev/{n}"))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found.push(SIM.into());
    found
}

pub fn holders(path: &str) -> Vec<String> {
    let Ok(target) = std::fs::canonicalize(path) else {
        return Vec::new();
    };
    let me = std::process::id().to_string();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in procs.filter_map(Result::ok) {
        let pid = entry.file_name().to_string_lossy().into_owned();
        if pid == me || !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(entry.path().join("fd")) else {
            continue;
        };
        let open = fds
            .filter_map(Result::ok)
            .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|l| l == target));
        if open {
            let name = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
            found.push(format!("{} (pid {pid})", name.trim()));
        }
    }
    found
}

pub fn open(path: &str) -> io::Result<Box<dyn Port>> {
    if path.eq_ignore_ascii_case(SIM) {
        return Ok(Box::new(sim::Sim::new(sim::Options::default()).device()));
    }
    let port = serialport::new(path, BAUD)
        .timeout(Duration::from_millis(5))
        .open()
        .map_err(io::Error::from)?;
    Ok(Box::new(port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_other_processes_holding_a_file() {
        let path = std::env::temp_dir().join(format!("ttycnc-holders-{}", std::process::id()));
        std::fs::write(&path, "").unwrap();
        let path = path.to_string_lossy().into_owned();
        assert!(holders(&path).is_empty());
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .stdin(std::fs::File::open(&path).unwrap())
            .spawn()
            .unwrap();
        let found = holders(&path);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&path);
        assert_eq!(found, vec![format!("sleep (pid {})", child.id())]);
    }
}
