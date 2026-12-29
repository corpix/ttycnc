use std::sync::Arc;
use std::time::{Duration, Instant};

use ttycnc::dialect::{Dialect, Grbl11, SpindleState, State};
use ttycnc::gcode::{Program, Rates};
use ttycnc::machine::{Command, Device, Event, Handle, Link, RunView, Snapshot};
use ttycnc::sim::{Options, Sim, SimEvent, Stats};

struct Rig {
    sim: Sim,
    handle: Handle,
    events: Vec<Event>,
}

#[test]
fn spindle_toggle_starts_at_the_set_speed() {
    let mut rig = Rig::fast();
    let spindle = |s: &Snapshot| s.status.as_ref().and_then(|s| s.spindle_state.clone());
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Off)
    });
    assert_eq!(rig.handle.snapshot().spindle_max, Some(24000.0));
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    let on = rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Clockwise)
    });
    assert_eq!(on.status.unwrap().spindle, Some(8000.0));
    let seq = on.status_sequence;
    rig.wait(Duration::from_secs(1), |s, _| s.status_sequence > seq + 1);
    assert_eq!(
        spindle(&rig.handle.snapshot()),
        Some(SpindleState::Clockwise)
    );
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Off)
    });

    rig.handle.send(Command::Send {
        id: 91,
        line: "M4 S5000".into(),
    });
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Counterclockwise)
    });
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Off)
    });

    rig.handle.send(Command::Send {
        id: 92,
        line: "M3 S0".into(),
    });
    rig.wait(Duration::from_secs(3), |_, events| {
        events.iter().any(|e| {
            matches!(
                e,
                Event::LineDone {
                    id: 92,
                    error: None
                }
            )
        })
    });
    let seq = rig.handle.snapshot().status_sequence;
    rig.wait(Duration::from_secs(1), |s, _| s.status_sequence > seq + 1);
    assert_eq!(spindle(&rig.handle.snapshot()), Some(SpindleState::Off));
    rig.handle.send(Command::ToggleSpindle { rpm: 12000.0 });
    let on = rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Clockwise)
    });
    assert_eq!(on.status.unwrap().spindle, Some(12000.0));
    rig.handle.send(Command::ToggleSpindle { rpm: 12000.0 });
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Off)
    });

    for (rpm, why) in [(0.0, "above 0"), (30000.0, "maximum")] {
        rig.handle.send(Command::ToggleSpindle { rpm });
        rig.wait(Duration::from_secs(3), |_, e| {
            e.iter()
                .any(|e| matches!(e, Event::Rejected(t) if t.contains(why)))
        });
    }
    let lines: Vec<_> = rig
        .sim
        .stats()
        .events
        .into_iter()
        .filter_map(|e| {
            if let SimEvent::Line(line) = e {
                Some(line)
            } else {
                None
            }
        })
        .filter(|l| l.starts_with('M'))
        .collect();
    assert_eq!(
        lines,
        ["M3S8000", "M5", "M4S5000", "M5", "M3S0", "M3S12000", "M5"]
    );
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Clockwise)
    });
    rig.handle.send(Command::Reset);
    rig.wait(Duration::from_secs(3), |s, _| {
        spindle(s) == Some(SpindleState::Off)
    });
}

#[test]
fn spindle_toggle_is_refused_during_jobs_macros_and_invalid_controller_modes() {
    let mut rig = Rig::fast();
    let program = Arc::new(Program::parse("G21\nG4 P100", &Rates::default(), &|_| {
        Vec::new()
    }));
    rig.start("busy", &program);
    rig.wait(Duration::from_secs(3), |s, _| s.run == RunView::Running);
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    rig.wait(Duration::from_secs(3), |_, e| {
        e.iter()
            .any(|e| matches!(e, Event::Rejected(t) if t.contains("spindle toggle")))
    });
    assert!(
        !rig.sim
            .stats()
            .events
            .iter()
            .any(|e| matches!(e, SimEvent::Line(l) if l.starts_with("M3") || l == "M5"))
    );

    let mut rig = Rig::fast();
    let (reply, rx) = std::sync::mpsc::channel();
    rig.handle.send(Command::BeginMacro {
        id: 1,
        name: "busy".into(),
        reply,
    });
    assert!(rx.recv_timeout(Duration::from_secs(3)).unwrap());
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    rig.wait(Duration::from_secs(3), |_, e| {
        e.iter()
            .any(|e| matches!(e, Event::Rejected(t) if t.contains("macro")))
    });
    assert!(
        !rig.sim
            .stats()
            .events
            .iter()
            .any(|e| matches!(e, SimEvent::Line(l) if l.starts_with("M3") || l == "M5"))
    );

    let mut rig = Rig::new(Options {
        report_inches: true,
        ..Options::default()
    });
    rig.handle.send(Command::ToggleSpindle { rpm: 8000.0 });
    rig.wait(Duration::from_secs(3), |_, e| {
        e.iter()
            .any(|e| matches!(e, Event::Rejected(t) if t.contains("metric")))
    });
    assert!(
        !rig.sim
            .stats()
            .events
            .iter()
            .any(|e| matches!(e, SimEvent::Line(l) if l.starts_with("M3") || l == "M5"))
    );
}

impl Rig {
    fn new(options: Options) -> Self {
        let sim = Sim::new(options);
        let handle = Handle::spawn(|| {});
        handle.send(Command::Attach {
            name: "Simulator".into(),
            device: Device(Box::new(sim.device())),
        });
        let mut rig = Self {
            sim,
            handle,
            events: Vec::new(),
        };
        rig.wait(Duration::from_secs(10), |s, _| {
            s.link == Link::Ready && s.status.is_some()
        });
        rig
    }

    fn fast() -> Self {
        Self::new(Options {
            scale: 20.0,
            ..Options::default()
        })
    }

    fn wait(
        &mut self,
        timeout: Duration,
        mut done: impl FnMut(&Snapshot, &[Event]) -> bool,
    ) -> Snapshot {
        let deadline = Instant::now() + timeout;
        loop {
            self.events.extend(self.handle.events());
            let snapshot = self.handle.snapshot();
            if done(&snapshot, &self.events) {
                return snapshot;
            }
            if Instant::now() > deadline {
                panic!(
                    "timed out\nsnapshot: {snapshot:?}\nevents: {:?}\nsim: {:?}",
                    self.events,
                    self.sim.stats()
                );
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn sim_until(&self, timeout: Duration, done: impl Fn(&Stats) -> bool) -> Stats {
        let deadline = Instant::now() + timeout;
        loop {
            let stats = self.sim.stats();
            if done(&stats) {
                return stats;
            }
            assert!(Instant::now() < deadline, "simulator: {stats:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn idle(&mut self) -> Snapshot {
        self.wait(Duration::from_secs(10), |s, _| {
            s.state() == Some(&State::Idle) && s.run == RunView::Idle && !s.jogging
        })
    }

    fn start(&mut self, name: &str, program: &Arc<Program>) {
        self.handle.send(Command::Start {
            name: name.into(),
            program: program.clone(),
        });
    }

    fn done(&mut self) -> Snapshot {
        self.wait(Duration::from_secs(60), |_, e| {
            e.iter().any(|e| matches!(e, Event::JobDone { .. }))
        })
    }
}

fn program(text: &str) -> Arc<Program> {
    let check = |b: &ttycnc::gcode::Block| Grbl11.check(b);
    Arc::new(Program::parse(text, &Rates::default(), &check))
}

fn data(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.002)
}

#[test]
fn connects_and_reads_settings() {
    let mut rig = Rig::fast();
    let s = rig.idle();
    assert_eq!(s.dialect, "Grbl 1.1");
    assert_eq!(s.version, "Grbl 1.1h");
    assert_eq!(s.settings.get(&110).map(String::as_str), Some("5000.000"));
    assert_eq!(s.rates.max_rate, [5000.0, 5000.0, 1000.0]);
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, Event::Connected { .. }))
    );
}

#[test]
fn arcs_stream_completely_without_overflow() {
    let mut rig = Rig::new(Options {
        scale: 50.0,
        ..Options::default()
    });
    let p = program(&data("arcs.nc"));
    assert_eq!(p.errors(), 0);
    let longest = p.lines.iter().map(|l| l.text.len() + 1).max().unwrap();
    rig.start("arcs", &p);
    let s = rig.done();
    let stats = rig.sim.stats();
    assert_eq!(stats.overflows, 0);
    assert!(stats.max_rx > 127 - longest, "max rx {}", stats.max_rx);
    assert!(stats.max_rx <= 127);
    assert!(stats.errors.is_empty(), "{:?}", stats.errors);
    let job_lines = stats
        .events
        .iter()
        .filter(|e| matches!(e, SimEvent::Line(l) if !l.starts_with('$')))
        .count();
    assert_eq!(job_lines, p.lines.len());
    assert!(close(stats.mpos, p.end), "{:?} vs {:?}", stats.mpos, p.end);
    assert!(close(s.mpos.unwrap(), p.end));
}

#[test]
fn simulator_reports_active_motion_even_when_later_blocks_are_queued() {
    let mut rig = Rig::fast();
    let p = program("G21\nG90\nG1 X20 F60\nG1 Y20\n");
    rig.start("execution-progress", &p);
    let snap = rig.wait(Duration::from_secs(3), |snap, _| {
        snap.wpos.is_some_and(|p| p[0] > 1.0 && p[0] < 19.0)
    });
    let job = snap.job.unwrap();
    assert_eq!(job.acked, p.lines.len());
    assert_eq!(job.executing, Some(2));
    assert_eq!(snap.wpos.unwrap()[1], 0.0);
    rig.done();
}

fn stop_rig() -> (Rig, Arc<Program>) {
    let mut rig = Rig::new(Options {
        scale: 4.0,
        ..Options::default()
    });
    let p = program(&data("slow.nc"));
    rig.start("slow", &p);
    rig.wait(Duration::from_secs(20), |s, _| {
        s.state() == Some(&State::Run) && s.mpos.is_some_and(|m| m[0] > 3.0)
    });
    (rig, p)
}

#[test]
fn stop_holds_before_reset_and_keeps_position() {
    let (mut rig, _) = stop_rig();
    rig.handle.send(Command::Stop);
    rig.wait(Duration::from_secs(20), |_, e| {
        e.iter().any(|e| matches!(e, Event::JobStopped { .. }))
    });
    let s = rig.idle();
    let stats = rig.sim.stats();
    assert_eq!(stats.resets_losing_position, 0);
    assert!(!stats.alarm);
    let control: Vec<&SimEvent> = stats
        .events
        .iter()
        .filter(|e| matches!(e, SimEvent::Hold { .. } | SimEvent::Reset { .. }))
        .collect();
    assert_eq!(
        control,
        vec![
            &SimEvent::Hold { moving: true },
            &SimEvent::Reset { moving: false }
        ]
    );
    let target = stats.mpos;
    let after = rig.wait(Duration::from_secs(5), |s, _| {
        s.mpos.is_some_and(|m| close(m, target))
    });
    assert!(close(after.mpos.unwrap(), stats.mpos));
    assert_eq!(s.run, RunView::Idle);
}

#[test]
fn hold_and_resume_finish_at_the_end() {
    let (mut rig, p) = stop_rig();
    rig.handle.send(Command::Hold);
    let held = rig.wait(Duration::from_secs(10), |s, _| {
        s.state() == Some(&State::Hold(0)) && s.run == RunView::Holding
    });
    std::thread::sleep(Duration::from_millis(300));
    let still = rig.handle.snapshot();
    assert!(close(held.mpos.unwrap(), still.mpos.unwrap()));
    rig.handle.send(Command::Resume);
    rig.done();
    let stats = rig.sim.stats();
    assert!(close(stats.mpos, p.end), "{:?}", stats.mpos);
    assert_eq!(stats.holds, 1);
    assert_eq!(stats.resets, 0);
}

#[test]
fn jog_steps_move_exactly() {
    let mut rig = Rig::fast();
    rig.idle();
    for (delta, feed) in [
        ([1.0, 0.0, 0.0], 1000.0),
        ([0.0, 0.1, 0.0], 500.0),
        ([0.0, 0.0, -10.0], 300.0),
        ([0.01, 0.0, 0.0], 100.0),
    ] {
        let before = rig.sim.stats().mpos;
        rig.handle.send(Command::Jog { delta, feed });
        rig.wait(Duration::from_secs(10), |s, _| {
            s.state() == Some(&State::Jog) || s.mpos.is_some_and(|m| !close(m, before))
        });
        rig.idle();
        let after = rig.sim.stats().mpos;
        for i in 0..3 {
            assert!(
                (after[i] - before[i] - delta[i]).abs() < 1e-9,
                "{before:?} -> {after:?} for {delta:?}"
            );
        }
    }
    let stats = rig.sim.stats();
    assert!(
        stats.setting_writes.is_empty(),
        "{:?}",
        stats.setting_writes
    );
    assert_eq!(stats.jogs[0], "$J=G91G21X1F1000");
}

#[test]
fn continuous_jog_stops_after_release() {
    let mut rig = Rig::fast();
    rig.idle();
    rig.handle.send(Command::JogStart {
        direction: [1.0, 0.0, 0.0],
        feed: 600.0,
    });
    rig.wait(Duration::from_secs(5), |s, _| {
        s.mpos.is_some_and(|m| m[0] > 5.0)
    });
    rig.handle.send(Command::JogStop);
    rig.idle();
    let stopped = rig.sim.stats();
    std::thread::sleep(Duration::from_millis(300));
    let later = rig.sim.stats();
    assert_eq!(stopped.mpos, later.mpos);
    let cancel = later
        .events
        .iter()
        .position(|e| *e == SimEvent::JogCancel)
        .expect("jog cancel sent");
    assert!(
        !later.events[cancel..]
            .iter()
            .any(|e| matches!(e, SimEvent::Line(l) if l.starts_with("$J="))),
        "jog lines after cancel"
    );
    let overrun = later.mpos[0];
    assert!(overrun < 5.0 + 600.0 / 60.0 * 1.5, "overrun to {overrun}");
}

#[test]
fn error_in_job_holds_and_resume_continues() {
    let mut rig = Rig::fast();
    rig.idle();
    let p = program("G1 X5 F600\nG41\nG1 X10\n");
    assert_eq!(p.errors(), 1);
    rig.start("err", &p);
    let s = rig.wait(Duration::from_secs(10), |s, _| {
        s.run == RunView::HeldOnError
    });
    assert!(s.job.is_some());
    assert!(rig.events.iter().any(|e| matches!(
        e,
        Event::Error {
            code: 20,
            source: Some(2),
            ..
        }
    )));
    rig.handle.send(Command::Resume);
    rig.done();
    assert!(close(rig.sim.stats().mpos, [10.0, 0.0, 0.0]));
}

#[test]
fn alarm_aborts_job_and_unlock_recovers() {
    let (mut rig, _) = stop_rig();
    rig.sim.alarm(1);
    let s = rig.wait(Duration::from_secs(10), |s, e| {
        s.state() == Some(&State::Alarm)
            && s.run == RunView::Idle
            && e.iter().any(|e| matches!(e, Event::Alarm { code: 1, .. }))
            && e.iter().any(|e| matches!(e, Event::JobStopped { .. }))
    });
    assert!(s.job.is_none());
    rig.wait(Duration::from_secs(5), |s, _| s.in_flight == 0);
    rig.handle.send(Command::Unlock);
    rig.idle();
}

#[test]
fn set_zero_and_go_back_to_zero() {
    let mut rig = Rig::fast();
    rig.idle();
    rig.handle.send(Command::Jog {
        delta: [3.0, 4.0, -1.0],
        feed: 1000.0,
    });
    rig.wait(Duration::from_secs(5), |s, _| {
        s.mpos.is_some_and(|m| close(m, [3.0, 4.0, -1.0]))
    });
    rig.idle();
    rig.handle.send(Command::SetZero([true, true, true]));
    rig.wait(Duration::from_secs(5), |s, _| {
        s.wpos.is_some_and(|w| close(w, [0.0; 3]))
            && s.wco.is_some_and(|w| close(w, [3.0, 4.0, -1.0]))
    });
    rig.handle.send(Command::Jog {
        delta: [-2.0, 1.0, -2.0],
        feed: 1000.0,
    });
    rig.wait(Duration::from_secs(5), |s, _| {
        s.wpos.is_some_and(|w| close(w, [-2.0, 1.0, -2.0]))
    });
    rig.idle();
    rig.handle.send(Command::GoToZero { feed: 1000.0 });
    rig.wait(Duration::from_secs(10), |s, _| {
        s.wpos.is_some_and(|w| close(w, [0.0; 3]))
    });
    let jogs = rig.sim.stats().jogs;
    assert_eq!(
        &jogs[jogs.len() - 2..],
        ["$J=G90G21Z0F1000", "$J=G90G21X0Y0F1000"]
    );
    assert!(rig.sim.stats().setting_writes.is_empty());
}

#[test]
fn reset_while_idle_resyncs() {
    let mut rig = Rig::fast();
    rig.idle();
    rig.handle.send(Command::Reset);
    rig.sim_until(Duration::from_secs(5), |s| s.resets == 1);
    rig.idle();
    let stats = rig.sim.stats();
    assert_eq!(stats.resets_losing_position, 0);
    assert!(!stats.alarm);
    assert_eq!(stats.holds, 0);
}

#[test]
fn work_position_form_derives_machine_position() {
    let mut rig = Rig::new(Options {
        scale: 20.0,
        settings10: 0,
        ..Options::default()
    });
    rig.idle();
    rig.handle.send(Command::Jog {
        delta: [2.0, 0.0, 0.0],
        feed: 1000.0,
    });
    rig.wait(Duration::from_secs(5), |s, _| {
        s.wpos.is_some_and(|w| close(w, [2.0, 0.0, 0.0]))
    });
    rig.idle();
    rig.handle.send(Command::SetZero([true, false, false]));
    let s = rig.wait(Duration::from_secs(5), |s, _| {
        s.wpos.is_some_and(|w| close(w, [0.0; 3]))
    });
    assert!(s.status.as_ref().unwrap().mpos.is_none());
    assert!(close(s.mpos.unwrap(), [2.0, 0.0, 0.0]), "{s:?}");
}

#[test]
fn stalled_stop_asks_and_resets_on_request() {
    let (mut rig, _) = stop_rig();
    rig.sim.stick_hold(true);
    rig.handle.send(Command::Stop);
    let s = rig.wait(Duration::from_secs(10), |_, e| {
        e.iter().any(|e| matches!(e, Event::StopStalled { .. }))
    });
    assert_eq!(s.run, RunView::Stopping);
    assert_eq!(s.state(), Some(&State::Hold(1)));
    assert_eq!(rig.sim.stats().resets, 0);
    rig.handle.send(Command::ResetNow);
    rig.wait(Duration::from_secs(10), |_, e| {
        e.iter().any(|e| matches!(e, Event::JobStopped { .. }))
    });
    rig.idle();
    let stats = rig.sim.stats();
    assert_eq!((stats.holds, stats.resets), (1, 1));
}

#[test]
fn connects_when_homing_locks_the_controller() {
    let mut rig = Rig::new(Options {
        scale: 20.0,
        homing: true,
        ..Options::default()
    });
    let s = rig.wait(Duration::from_secs(5), |s, _| {
        s.state() == Some(&State::Alarm)
    });
    assert_eq!(s.link, Link::Ready);
}

#[test]
fn sends_single_lines_and_reports_them() {
    let mut rig = Rig::fast();
    rig.idle();
    rig.handle.send(Command::Send {
        id: 1,
        line: "g1 x2 f600".into(),
    });
    rig.handle.send(Command::Send {
        id: 2,
        line: "M6".into(),
    });
    rig.handle.send(Command::Send {
        id: 3,
        line: "G1 X(".into(),
    });
    let done = |id: u64| {
        move |_: &Snapshot, e: &[Event]| {
            e.iter()
                .any(|e| matches!(e, Event::LineDone { id: i, .. } if *i == id))
        }
    };
    rig.wait(Duration::from_secs(5), done(1));
    rig.wait(Duration::from_secs(5), done(2));
    rig.wait(Duration::from_secs(5), done(3));
    let result = |id: u64| {
        rig.events.iter().find_map(|e| match e {
            Event::LineDone { id: i, error } if *i == id => Some(error.clone()),
            _ => None,
        })
    };
    assert_eq!(result(1), Some(None));
    assert!(result(2).unwrap().unwrap().starts_with("error 20"));
    assert!(result(3).unwrap().unwrap().contains("no number"));
    rig.wait(Duration::from_secs(5), |s, _| {
        s.mpos.is_some_and(|m| close(m, [2.0, 0.0, 0.0]))
    });
    assert!(
        rig.sim
            .stats()
            .events
            .contains(&SimEvent::Line("G1X2F600".into()))
    );
}

#[test]
fn lines_are_refused_while_a_job_runs() {
    let (mut rig, _) = stop_rig();
    rig.handle.send(Command::Send {
        id: 7,
        line: "G0 X0".into(),
    });
    rig.wait(Duration::from_secs(5), |_, e| {
        e.iter()
            .any(|e| matches!(e, Event::LineDone { id: 7, error: Some(m) } if m.contains("busy")))
    });
}

#[test]
fn remote_listeners_get_events() {
    let mut rig = Rig::fast();
    rig.idle();
    let remote = rig.handle.remote();
    let first = remote.subscribe();
    let second = remote.clone().subscribe();
    drop(second);
    remote.send(Command::Send {
        id: 9,
        line: "G0 X1".into(),
    });
    let got = first.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(got, Event::LineDone { id: 9, error: None });
    rig.wait(Duration::from_secs(5), |_, e| {
        e.contains(&Event::LineDone { id: 9, error: None })
    });
    assert!(remote.snapshot().link == Link::Ready);
}

#[test]
fn probe_results_arrive_as_events() {
    let mut rig = Rig::new(Options {
        scale: 20.0,
        probe_z: Some(-3.0),
        ..Options::default()
    });
    rig.idle();
    rig.handle.send(Command::Send {
        id: 1,
        line: "G38.2 Z-10 F200".into(),
    });
    rig.wait(Duration::from_secs(10), |_, e| {
        e.contains(&Event::LineDone { id: 1, error: None })
    });
    let probe = rig
        .events
        .iter()
        .position(|e| matches!(e, Event::Probe { .. }));
    let done = rig
        .events
        .iter()
        .position(|e| *e == Event::LineDone { id: 1, error: None });
    assert!(probe < done);
    assert!(rig.events.contains(&Event::Probe {
        mpos: [0.0, 0.0, -3.0],
        hit: true
    }));
    let s = rig.wait(Duration::from_secs(5), |s, _| {
        s.status.as_ref().is_some_and(|st| st.pins.contains('P'))
    });
    assert!(s.mpos.unwrap()[2] < -3.0);
}

#[test]
fn blocking_validation_rejects_inch_jobs_and_commands_before_sending() {
    let mut rig = Rig::fast();
    rig.idle();
    let mut p = program("G21\nG0 X1\nG20\nG1 X2 F10");
    assert_eq!(p.blocking_issue().unwrap().source, 3);
    Arc::make_mut(&mut p).issues.clear();
    rig.start("inch", &p);
    rig.wait(Duration::from_secs(2), |_, events| {
        events
            .iter()
            .any(|e| matches!(e, Event::Rejected(m) if m.contains("only metric")))
    });
    for (id, line) in ["G20 G0 X1", "$J=G20G91X1F10", "$N0=G20", "$13=1"]
        .iter()
        .enumerate()
    {
        rig.handle.send(Command::Send {
            id: id as u64,
            line: (*line).into(),
        });
    }
    rig.wait(Duration::from_secs(2), |_, events| events.iter().filter(|e| matches!(e, Event::LineDone { error: Some(m), .. } if m.contains("only metric"))).count() == 4);
    let stats = rig.sim.stats();
    assert!(close(stats.mpos, [0.0; 3]));
    assert!(stats.setting_writes.is_empty());
    assert!(
        !stats
            .events
            .iter()
            .any(|e| matches!(e, SimEvent::Line(l) if !l.starts_with('$')))
    );
    let metric = program("G21 G90\nG1 X1 F600");
    rig.start("metric", &metric);
    rig.done();
    assert!(close(rig.sim.stats().mpos, [1.0, 0.0, 0.0]));
}

#[test]
fn controller_validation_blocks_inch_modes_and_hides_unusable_positions() {
    for options in [
        Options {
            report_inches: true,
            ..Options::default()
        },
        Options {
            inches: true,
            ..Options::default()
        },
    ] {
        let mut rig = Rig::new(options);
        let snapshot = rig.handle.snapshot();
        let error = snapshot.validation_error.unwrap();
        assert!(error.contains("Only metric"), "{error}");
        assert!(snapshot.mpos.is_none() && snapshot.wpos.is_none());
        assert!(snapshot.status.unwrap().feed.is_none());
        rig.handle.send(Command::Jog {
            delta: [1.0, 0.0, 0.0],
            feed: 100.0,
        });
        rig.wait(Duration::from_secs(2), |_, events| {
            events
                .iter()
                .any(|e| matches!(e, Event::Rejected(m) if m.contains("Only metric")))
        });
        rig.handle.send(Command::Send {
            id: 99,
            line: "G1 X1 F100".into(),
        });
        rig.wait(Duration::from_secs(2), |_, events| events.iter().any(|e| matches!(e, Event::LineDone { id: 99, error: Some(m) } if m.contains("Only metric"))));
        assert!(rig.sim.stats().jogs.is_empty());
        assert!(rig.sim.stats().setting_writes.is_empty());
        assert!(close(rig.sim.stats().mpos, [0.0; 3]));
    }
}
