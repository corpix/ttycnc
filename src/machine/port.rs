use std::any::Any;
use std::fmt;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::time::Duration;

use crate::sim;

pub const BAUD: u32 = 115_200;
pub const SIM: &str = "Simulator";

pub trait Port: Read + Write + Send {
    fn simulator(&mut self) -> Option<&mut sim::Device>;
}

impl<T: Read + Write + Send + 'static> Port for T {
    fn simulator(&mut self) -> Option<&mut sim::Device> {
        (self as &mut dyn Any).downcast_mut()
    }
}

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

fn keep_dtr(fd: BorrowedFd<'_>) -> io::Result<()> {
    use rustix::termios::{ControlModes, OptionalActions, tcgetattr, tcsetattr};
    let mut termios = tcgetattr(fd)?;
    termios.control_modes.remove(ControlModes::HUPCL);
    tcsetattr(fd, OptionalActions::Now, &termios)?;
    Ok(())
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
        .open_native()
        .map_err(io::Error::from)?;
    keep_dtr(unsafe { BorrowedFd::borrow_raw(port.as_raw_fd()) })?;
    Ok(Box::new(port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_ports_keep_dtr_after_close() {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        use rustix::termios::{ControlModes, tcgetattr};

        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let path = ptsname(&master, Vec::new()).unwrap().into_string().unwrap();
        let held = std::fs::File::open(&path).unwrap();
        let port = open(&path).unwrap();
        assert!(
            !tcgetattr(&held)
                .unwrap()
                .control_modes
                .contains(ControlModes::HUPCL)
        );
        drop(port);
    }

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
