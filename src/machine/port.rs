use std::fmt;
use std::io::{self, Read, Write};
use std::time::Duration;

use crate::sim;

pub const BAUD: u32 = 115_200;
pub const SIM: &str = "sim";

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

pub fn open(path: &str) -> io::Result<Box<dyn Port>> {
    if path == SIM {
        return Ok(Box::new(sim::Sim::new(sim::Options::default()).device()));
    }
    let port = serialport::new(path, BAUD)
        .timeout(Duration::from_millis(5))
        .open()
        .map_err(io::Error::from)?;
    Ok(Box::new(port))
}
