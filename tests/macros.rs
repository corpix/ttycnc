use std::time::{Duration, Instant};

use ttycnc::dialect::State;
use ttycnc::machine::{Command, Device, Handle, Link};
use ttycnc::macros::{Request, Running, start};
use ttycnc::sim::{Options, Sim};

struct Rig {
    sim: Sim,
    handle: Handle,
}

impl Rig {
    fn new(options: Options) -> Self {
        let sim = Sim::new(options);
        let handle = Handle::spawn(|| {});
        handle.send(Command::Attach {
            name: "Simulator".into(),
            device: Device(Box::new(sim.device())),
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let s = handle.snapshot();
            if s.link == Link::Ready && s.state() == Some(&State::Idle) && s.wpos.is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "no connection");
            std::thread::sleep(Duration::from_millis(10));
        }
        Self { sim, handle }
    }

    fn start(&self, source: &str) -> Running {
        start("test".into(), source.into(), self.handle.remote(), || {})
    }
}

fn finish(running: &Running, timeout: Duration) -> (Result<(), String>, Vec<Request>) {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match running.requests.recv_timeout(left) {
            Ok(Request::Finished(result)) => return (result, seen),
            Ok(other) => seen.push(other),
            Err(_) => panic!("macro did not finish; saw {seen:?}"),
        }
    }
}

fn options() -> Options {
    Options {
        scale: 20.0,
        ..Options::default()
    }
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.002)
}

#[test]
fn sends_lines_and_waits_for_the_machine() {
    let rig = Rig::new(options());
    let running = rig.start(
        r#"
        fn main() {
            send("G1 X4 Y2 F1200");
            wait_idle();
            let p = wpos();
            print(`at ${p.x} ${p.y}`);
            msg("moved");
        }
        "#,
    );
    let (result, seen) = finish(&running, Duration::from_secs(10));
    assert_eq!(result, Ok(()));
    assert!(
        seen.contains(&Request::Log("at 4.0 2.0".into())),
        "{seen:?}"
    );
    assert!(seen.contains(&Request::Message("moved".into())));
    assert!(close(rig.sim.stats().mpos, [4.0, 2.0, 0.0]));
}

#[test]
fn top_level_scripts_run_without_main() {
    let rig = Rig::new(options());
    let (result, _) = finish(
        &rig.start("send(\"G0 X1\"); wait_idle();"),
        Duration::from_secs(10),
    );
    assert_eq!(result, Ok(()));
    assert!(close(rig.sim.stats().mpos, [1.0, 0.0, 0.0]));
}

#[test]
fn probing_returns_the_trigger_point_and_sets_zero() {
    let rig = Rig::new(Options {
        probe_z: Some(-7.5),
        ..options()
    });
    let running = rig.start(
        r#"
        const PLATE = 10.0;
        fn main() {
            let p = probe_z(-20, 300);
            print(`hit ${p.z}`);
            let here = wpos();
            set_zero("Z", global::PLATE + here.z - p.z);
            wait_idle();
        }
        fn on_probe(p) { print(`hook ${p.hit}`); }
        "#,
    );
    let (result, seen) = finish(&running, Duration::from_secs(10));
    assert_eq!(result, Ok(()));
    assert!(seen.contains(&Request::Log("hit -7.5".into())), "{seen:?}");
    assert!(seen.contains(&Request::Log("hook true".into())), "{seen:?}");
    let stats = rig.sim.stats();
    let contact_work_z = -7.5 - stats.wco[2];
    assert!((contact_work_z - 10.0).abs() < 1e-3, "wco {:?}", stats.wco);
    assert!(stats.mpos[2] < -7.5);
    assert!(stats.events.iter().any(|e| matches!(e,
        ttycnc::sim::SimEvent::Line(l) if l == "G21G90G94G38.2Z-20.0000F300")));
}

#[test]
fn a_probe_miss_fails_the_macro_after_the_alarm_hook() {
    let rig = Rig::new(Options {
        probe_z: Some(-50.0),
        ..options()
    });
    let running = rig.start(
        r#"
        fn main() { probe_z(-3, 600); print("unreachable"); }
        fn on_alarm(code, text) { print(`alarm hook ${code}`); }
        "#,
    );
    let (result, seen) = finish(&running, Duration::from_secs(10));
    assert!(result.unwrap_err().contains("alarm 5"));
    assert!(
        seen.contains(&Request::Log("alarm hook 5".into())),
        "{seen:?}"
    );
    assert!(!seen.contains(&Request::Log("unreachable".into())));
}

#[test]
fn hooks_see_state_and_pin_changes() {
    let rig = Rig::new(Options {
        probe_z: Some(-5.0),
        scale: 1.0,
        ..options()
    });
    let running = rig.start(
        r#"
        fn main() { probe_z(-10, 300); wait_idle(); }
        fn on_state(before, after) { print(`state ${before}->${after}`); }
        fn on_pins(before, after) { print(`pins ${before}->${after}`); }
        "#,
    );
    let (result, seen) = finish(&running, Duration::from_secs(10));
    assert_eq!(result, Ok(()));
    assert!(seen.contains(&Request::Log("pins ->P".into())), "{seen:?}");
    assert!(
        seen.iter()
            .any(|r| matches!(r, Request::Log(l) if l == "state Idle->Run")),
        "{seen:?}"
    );
}

#[test]
fn abort_ends_a_busy_loop() {
    let rig = Rig::new(options());
    let running = rig.start("let n = 0; loop { n += 1; }");
    std::thread::sleep(Duration::from_millis(200));
    running.abort();
    let (result, _) = finish(&running, Duration::from_secs(2));
    assert_eq!(result, Err("stopped".into()));
}

#[test]
fn abort_ends_a_wait() {
    let rig = Rig::new(options());
    let running = rig.start("sleep(60);");
    std::thread::sleep(Duration::from_millis(100));
    running.abort();
    let (result, _) = finish(&running, Duration::from_secs(2));
    assert_eq!(result, Err("stopped".into()));
}

#[test]
fn errors_name_the_line() {
    let rig = Rig::new(options());
    let (result, _) = finish(&rig.start("let a = 1;\nlet b = ;"), Duration::from_secs(2));
    assert!(result.unwrap_err().contains("line 2"));
    let rig = Rig::new(options());
    let (result, _) = finish(
        &rig.start("send(\"G0 X1\");\nsend(\"M6\");"),
        Duration::from_secs(5),
    );
    let e = result.unwrap_err();
    assert!(
        e.contains("'M6' failed: error 20") && e.contains("line 2"),
        "{e}"
    );
}

#[test]
fn float_sleep_is_interruptible_and_invalid_waits_fail() {
    let rig = Rig::new(options());
    let running = rig.start("sleep(60.0);");
    std::thread::sleep(Duration::from_millis(100));
    running.abort();
    assert_eq!(
        finish(&running, Duration::from_secs(2)).0,
        Err("stopped".into())
    );
    let rig = Rig::new(options());
    let running = rig.start("sleep(-1);");
    assert!(
        finish(&running, Duration::from_secs(2))
            .0
            .unwrap_err()
            .contains("0..86400")
    );
}

#[test]
fn a_macro_excludes_other_macros_and_manual_motion() {
    let rig = Rig::new(options());
    let running = rig.start("print(\"ready\"); sleep(60);");
    assert_eq!(
        running
            .requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap(),
        Request::Log("ready".into())
    );
    let second = rig.start("send(\"G0 X100\");");
    assert!(finish(&second, Duration::from_secs(2)).0.is_err());
    let events = rig.handle.remote().subscribe();
    rig.handle.send(Command::Jog {
        delta: [10.0, 0.0, 0.0],
        feed: 100.0,
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(ttycnc::machine::Event::Rejected(reason)) =
            events.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            assert_eq!(reason, "a macro is running");
            break;
        }
        assert!(Instant::now() < deadline);
    }
    running.abort();
    assert!(finish(&running, Duration::from_secs(2)).0.is_err());
    assert!(close(rig.sim.stats().mpos, [0.0; 3]));
}

fn next_window(running: &Running) -> ttycnc::macros::Window {
    loop {
        match running
            .requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
        {
            Request::Window(w) => return w,
            Request::Finished(result) => panic!("finished before window: {result:?}"),
            _ => {}
        }
    }
}

#[test]
fn windows_validate_fields_and_return_answers() {
    use ttycnc::macros::{Reply, Value};
    let rig = Rig::new(options());
    let running = rig.start(
        r#"
        let w = window("Setup");
        w.number("plate", "Plate", 10, #{ min: 0, max: 50, step: 0.01 });
        w.choice("touches", "Touches", ["1", "2"], "2");
        w.check("enabled", "Enabled", true);
        w.buttons(["Probe", "Cancel"]);
        let r = ask(w);
        print(`${r.button}: ${r.plate}`);
    "#,
    );
    let w = next_window(&running);
    let mut reply = Reply {
        window: w.id,
        button: "Probe".into(),
        values: w.values(),
    };
    reply.values.insert("plate".into(), Value::Number(100.0));
    assert!(w.validate_reply(&reply).is_err());
    running.reply(reply.clone());
    assert!(
        running
            .requests
            .recv_timeout(Duration::from_millis(50))
            .is_err()
    );
    reply.values.insert("plate".into(), Value::Number(24.36));
    running.reply(reply);
    let (result, seen) = finish(&running, Duration::from_secs(3));
    assert_eq!(result, Ok(()));
    assert!(
        seen.contains(&Request::Log("Probe: 24.36".into())),
        "{seen:?}"
    );
}

#[test]
fn live_windows_deliver_buttons_during_sleep() {
    let rig = Rig::new(options());
    let running = rig.start(
        r#"
        let w = window("Working"); w.buttons(["Abort"]); w.open(); sleep(60);
        fn on_ui(id, values) { print(id); stop(); }
    "#,
    );
    let w = next_window(&running);
    running.reply(ttycnc::macros::Reply {
        window: w.id,
        button: "Abort".into(),
        values: w.values(),
    });
    let (result, seen) = finish(&running, Duration::from_secs(2));
    assert_eq!(result, Err("stopped".into()));
    assert!(seen.contains(&Request::Log("Abort".into())));
}

#[test]
fn invalid_windows_name_the_script_line_and_prompts_can_be_aborted() {
    let rig = Rig::new(options());
    let running = rig.start("let w = window(\"bad\");\nw.number(\"plate\", \"Plate\", 10, #{ min: 50, max: 10 });\nw.show();");
    let error = finish(&running, Duration::from_secs(2)).0.unwrap_err();
    assert!(
        error.contains("plate") && error.contains("line 3"),
        "{error}"
    );
    let rig = Rig::new(options());
    let running = rig.start("ask(\"Ready?\", [\"Go\", \"Cancel\"]);");
    next_window(&running);
    running.abort();
    assert_eq!(
        finish(&running, Duration::from_secs(2)).0,
        Err("stopped".into())
    );
}

#[test]
fn builtin_probe_sets_the_contact_height_after_two_touches() {
    use ttycnc::macros::{PROBE_Z, Reply, Value};
    let rig = Rig::new(Options {
        probe_z: Some(-7.5),
        ..options()
    });
    let running = rig.start(PROBE_Z);
    let w = next_window(&running);
    let mut values = w.values();
    values.insert("plate".into(), Value::Number(24.36));
    running.reply(Reply {
        window: w.id,
        button: "Probe".into(),
        values,
    });
    let (result, seen) = finish(&running, Duration::from_secs(10));
    assert_eq!(result, Ok(()), "{seen:?}");
    let stats = rig.sim.stats();
    assert!((-7.5 - stats.wco[2] - 24.36).abs() < 0.002, "{stats:?}");
    assert!(stats.mpos[2] > -7.5);
    let probes = stats
        .events
        .iter()
        .filter(|e| matches!(e, ttycnc::sim::SimEvent::Line(l) if l.contains("G38.2")))
        .count();
    assert_eq!(probes, 2);
    assert!(
        seen.iter()
            .any(|r| matches!(r, Request::Message(m) if m.contains("Probe Z complete")))
    );
}

#[test]
fn builtin_probe_cancel_never_moves_and_miss_never_sets_zero() {
    use ttycnc::macros::{PROBE_Z, Reply};
    let rig = Rig::new(options());
    let running = rig.start(PROBE_Z);
    let w = next_window(&running);
    running.reply(Reply {
        window: w.id,
        button: "Cancel".into(),
        values: w.values(),
    });
    assert_eq!(finish(&running, Duration::from_secs(3)).0, Ok(()));
    assert!(close(rig.sim.stats().mpos, [0.0; 3]));
    let running = rig.start(PROBE_Z);
    let w = next_window(&running);
    running.reply(Reply {
        window: w.id,
        button: "Probe".into(),
        values: w.values(),
    });
    assert!(finish(&running, Duration::from_secs(10)).0.is_err());
    assert!(close(rig.sim.stats().wco, [0.0; 3]));
    assert!(
        !rig.sim
            .stats()
            .events
            .iter()
            .any(|e| matches!(e, ttycnc::sim::SimEvent::Line(l) if l.contains("G10")))
    );
}

#[test]
fn external_reset_cancels_a_waiting_macro() {
    let rig = Rig::new(options());
    let running = rig.start("print(\"ready\"); sleep(60); send(\"G0 X100\");");
    assert_eq!(
        running
            .requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap(),
        Request::Log("ready".into())
    );
    rig.handle.send(Command::Reset);
    assert_eq!(
        finish(&running, Duration::from_secs(2)).0,
        Err("stopped".into())
    );
    assert!(close(rig.sim.stats().mpos, [0.0; 3]));
}

#[test]
fn excessive_output_fails_without_unbounded_messages() {
    let rig = Rig::new(options());
    let running = rig.start(&format!(
        "let text = \"{}\"; loop {{ print(text); }}",
        "x".repeat(16000)
    ));
    let (result, seen) = finish(&running, Duration::from_secs(3));
    let error = result.unwrap_err();
    assert!(error.contains("output limit"), "{error}");
    assert!(seen.len() < 70);
}

#[test]
fn aborting_motion_holds_before_reset_and_drops_later_lines() {
    use ttycnc::sim::SimEvent;
    let rig = Rig::new(Options {
        scale: 1.0,
        ..options()
    });
    let running = rig.start("send(\"G1 X100 F600\"); sleep(60); send(\"G0 X200\");");
    let deadline = Instant::now() + Duration::from_secs(5);
    while rig.sim.stats().mpos[0] < 0.5 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    running.abort();
    assert_eq!(
        finish(&running, Duration::from_secs(2)).0,
        Err("stopped".into())
    );
    while rig.sim.stats().resets == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let stats = rig.sim.stats();
    assert_eq!(stats.resets_losing_position, 0);
    let controls: Vec<_> = stats
        .events
        .iter()
        .filter(|e| matches!(e, SimEvent::Hold { .. } | SimEvent::Reset { .. }))
        .collect();
    assert_eq!(
        controls,
        vec![
            &SimEvent::Hold { moving: true },
            &SimEvent::Reset { moving: false }
        ]
    );
    assert!(!stats.events.contains(&SimEvent::Line("G0X200".into())));
}

#[test]
fn macros_cannot_bypass_blocking_validation() {
    let rig = Rig::new(options());
    let running = rig.start("send(\"G20\"); send(\"G0 X1\");");
    let error = finish(&running, Duration::from_secs(2)).0.unwrap_err();
    assert!(error.contains("only metric"), "{error}");
    assert!(close(rig.sim.stats().mpos, [0.0; 3]));
    assert!(
        !rig.sim
            .stats()
            .events
            .contains(&ttycnc::sim::SimEvent::Line("G20".into()))
    );
}

fn run_circle(rig: &Rig, zero: bool, travel: f64) -> Running {
    use ttycnc::macros::{PROBE_CIRCLE, Reply, Value};
    let running = rig.start(PROBE_CIRCLE);
    let window = next_window(&running);
    let mut values = window.values();
    values.insert("zero".into(), Value::Check(zero));
    values.insert("travel".into(), Value::Number(travel));
    running.reply(Reply {
        window: window.id,
        button: "Find center".into(),
        values,
    });
    running
}

#[test]
fn circle_probe_finds_an_offset_bore_with_eight_touches() {
    let rig = Rig::new(Options {
        probe_bore: Some(([3.0, -2.0], 10.0)),
        ..options()
    });
    let setup = rig.start("send(\"G10 L20 P0 X7 Y-4 Z5\"); wait_idle();");
    assert_eq!(finish(&setup, Duration::from_secs(3)).0, Ok(()));
    let before = rig.sim.stats().wco;
    let running = run_circle(&rig, false, 25.0);
    let (result, seen) = finish(&running, Duration::from_secs(30));
    assert_eq!(result, Ok(()), "{seen:?}");
    let stats = rig.sim.stats();
    assert!(close(stats.mpos, [3.0, -2.0, 0.0]), "{stats:?}");
    assert_eq!(stats.wco, before);
    assert_eq!(
        stats
            .events
            .iter()
            .filter(|e| matches!(e, ttycnc::sim::SimEvent::Line(l) if l.contains("G38.2")))
            .count(),
        8
    );
    assert!(
        seen.iter()
            .any(|r| matches!(r, Request::Message(m) if m.contains("Circle center found")))
    );
}

#[test]
fn circle_probe_can_set_xy_zero_without_changing_z() {
    let rig = Rig::new(Options {
        probe_bore: Some(([-2.0, 1.5], 7.0)),
        ..options()
    });
    let running = run_circle(&rig, true, 20.0);
    assert_eq!(finish(&running, Duration::from_secs(30)).0, Ok(()));
    let stats = rig.sim.stats();
    assert!(close(stats.mpos, [-2.0, 1.5, 0.0]));
    assert!(close(stats.wco, [-2.0, 1.5, 0.0]));
}

#[test]
fn circle_probe_cancel_and_miss_never_set_zero() {
    use ttycnc::macros::{PROBE_CIRCLE, Reply};
    let rig = Rig::new(Options {
        probe_bore: Some(([0.0, 0.0], 10.0)),
        ..options()
    });
    let running = rig.start(PROBE_CIRCLE);
    let window = next_window(&running);
    running.reply(Reply {
        window: window.id,
        button: "Cancel".into(),
        values: window.values(),
    });
    assert_eq!(finish(&running, Duration::from_secs(3)).0, Ok(()));
    assert!(close(rig.sim.stats().mpos, [0.0; 3]));
    let running = run_circle(&rig, true, 2.0);
    assert!(
        finish(&running, Duration::from_secs(5))
            .0
            .unwrap_err()
            .contains("alarm 5")
    );
    let stats = rig.sim.stats();
    assert_eq!(stats.wco, [0.0; 3]);
    assert!(stats.mpos[1].abs() < 0.001 && stats.mpos[2].abs() < 0.001);
    assert_eq!(
        stats
            .events
            .iter()
            .filter(|e| matches!(e, ttycnc::sim::SimEvent::Line(l) if l.contains("G38.2")))
            .count(),
        1
    );
}
