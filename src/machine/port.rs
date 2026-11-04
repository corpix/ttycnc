use std::io;
use std::time::Duration;

use serialport::SerialPort;

pub const BAUD: u32 = 115_200;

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
    found
}

pub fn open(path: &str) -> io::Result<Box<dyn SerialPort>> {
    serialport::new(path, BAUD)
        .timeout(Duration::from_millis(5))
        .open()
        .map_err(io::Error::from)
}
