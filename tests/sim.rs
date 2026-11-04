mod support;

use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

use support::fakegrbl::{Options, Sim};

fn open(
    sim: &Sim,
) -> (
    Box<dyn serialport::SerialPort>,
    BufReader<Box<dyn serialport::SerialPort>>,
) {
    let port = serialport::new(sim.path().to_string_lossy(), 115_200)
        .timeout(Duration::from_millis(500))
        .open()
        .expect("open pty");
    let reader = BufReader::new(port.try_clone().unwrap());
    (port, reader)
}

fn line(r: &mut BufReader<Box<dyn serialport::SerialPort>>) -> String {
    let mut s = String::new();
    r.read_line(&mut s).unwrap();
    s.trim().to_string()
}

#[test]
fn simulator_answers_and_moves() {
    let sim = Sim::start(Options {
        scale: 20.0,
        ..Options::default()
    });
    let (mut port, mut r) = open(&sim);
    assert_eq!(line(&mut r), "");
    assert_eq!(line(&mut r), "Grbl 1.1h ['$' for help]");
    port.write_all(b"G1 X10 F1000\n").unwrap();
    assert_eq!(line(&mut r), "ok");
    let s = sim.wait_for(Duration::from_secs(5), |s| {
        s.state == "Idle" && s.mpos[0] == 10.0
    });
    assert_eq!(s.lines, 1);
    port.write_all(b"?").unwrap();
    let status = line(&mut r);
    assert!(
        status.starts_with("<Idle|MPos:10.000,0.000,0.000|"),
        "{status}"
    );
    port.write_all(b"G1 X0\nM6\n").unwrap();
    assert_eq!(line(&mut r), "ok");
    assert_eq!(line(&mut r), "error:20");
}
