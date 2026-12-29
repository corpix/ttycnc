use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::Machine;

pub struct Device {
    machine: Arc<Mutex<Machine>>,
    last: Instant,
}

impl Device {
    pub(super) fn new(machine: Arc<Mutex<Machine>>) -> Self {
        Self {
            machine,
            last: Instant::now(),
        }
    }

    pub(crate) fn write_job_line(&mut self, bytes: &[u8], index: usize) {
        self.machine
            .lock()
            .unwrap()
            .receive_tagged(bytes, Some(index));
    }

    fn step(&mut self, buf: &mut [u8]) -> Option<usize> {
        let mut machine = self.machine.lock().unwrap();
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64() * machine.options.scale;
        self.last = now;
        machine.advance(dt);
        if machine.out.is_empty() {
            return None;
        }
        let n = buf.len().min(machine.out.len());
        buf[..n].copy_from_slice(&machine.out[..n]);
        machine.out.drain(..n);
        Some(n)
    }
}

impl Read for Device {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let deadline = Instant::now() + Duration::from_millis(5);
        loop {
            if let Some(n) = self.step(buf) {
                return Ok(n);
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Write for Device {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.machine.lock().unwrap().receive(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Options, Sim};

    #[test]
    fn partial_reads_preserve_reply_order() {
        const EXPECTED: &[u8] = b"Grbl 1.1h ['$' for help]\r\nok\r\nerror:20\r\n";
        let mut device = Sim::new(Options::default()).device();
        let mut first = [0; 2];
        device.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"\r\n");

        device.write_all(b"G21\nM6\n").unwrap();
        let mut rest = [0; EXPECTED.len()];
        device.read_exact(&mut rest).unwrap();
        assert_eq!(&rest[..], EXPECTED);
    }
}
