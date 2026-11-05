#[allow(dead_code)]
#[path = "../tests/support/fakegrbl.rs"]
mod fakegrbl;

use std::io::BufRead;

fn main() {
    let mut args = std::env::args().skip(1);
    let link = args.next().unwrap_or_else(|| {
        eprintln!("usage: fakegrbl <link> [scale] [homing]");
        std::process::exit(2);
    });
    let scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let homing = args.next().as_deref() == Some("homing");
    let sim = fakegrbl::Sim::start(fakegrbl::Options {
        scale,
        homing,
        ..fakegrbl::Options::default()
    });
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(sim.path(), &link).expect("link");
    println!(
        "{} -> {}; type \"alarm N\" to raise an alarm",
        link,
        sim.path().display()
    );
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["alarm", code] => match code.parse() {
                Ok(code) => sim.alarm(code),
                Err(_) => eprintln!("bad alarm code {code:?}"),
            },
            [] => {}
            _ => eprintln!("commands: alarm N"),
        }
    }
    std::thread::park();
}
