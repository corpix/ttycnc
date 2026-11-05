use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rhai::{CallFnOptions, Dynamic, Engine, EvalAltResult, Map, NativeCallContext, Scope};

use crate::dialect::State;
use crate::machine::{Command, Event, Remote, Snapshot};

const LINE_TIMEOUT: f64 = 600.0;
const IDLE_TIMEOUT: f64 = 600.0;
const IDLE_SETTLE: Duration = Duration::from_millis(300);
const TICK: Duration = Duration::from_millis(10);

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

pub(super) type Fail = Box<EvalAltResult>;

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Log(String),
    Message(String),
    Window(super::Window),
    CloseWindow(u64),
    Finished(Result<(), String>),
}

pub struct Running {
    pub name: String,
    pub requests: Receiver<Request>,
    replies: Sender<super::Reply>,
    abort: Arc<AtomicBool>,
    remote: Remote,
    owner: u64,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    pub fn reply(&self, reply: super::Reply) {
        let _ = self.replies.send(reply);
    }

    pub fn abort(&self) {
        self.abort.store(true, Ordering::Relaxed);
        self.remote.send(Command::EndMacro {
            id: self.owner,
            stop: true,
        });
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.abort();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn start(
    name: String,
    source: String,
    remote: Remote,
    notify: impl Fn() + Send + Sync + 'static,
) -> Running {
    let (tx, requests) = mpsc::channel();
    let (replies, answers) = mpsc::channel();
    let abort = Arc::new(AtomicBool::new(false));
    let events = remote.subscribe();
    let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
    let thread = {
        let abort = abort.clone();
        let remote = remote.clone();
        let name = name.clone();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        std::thread::Builder::new()
            .name("macro".into())
            .spawn(move || {
                let (reply, accepted) = mpsc::channel();
                remote.send(Command::BeginMacro {
                    id: owner,
                    name,
                    reply,
                });
                if accepted.recv_timeout(Duration::from_secs(5)) != Ok(true) {
                    let _ = tx.send(Request::Finished(Err(
                        "macro needs an idle, connected machine".into(),
                    )));
                    notify();
                    return;
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(
                        &source,
                        remote.clone(),
                        events,
                        abort,
                        tx.clone(),
                        notify.clone(),
                        (owner, answers),
                    )
                }))
                .unwrap_or_else(|_| Err("the macro runner failed".to_string()));
                remote.send(Command::EndMacro {
                    id: owner,
                    stop: result.is_err(),
                });
                let _ = tx.send(Request::Finished(result));
                notify();
            })
            .expect("spawn macro thread")
    };
    Running {
        name,
        requests,
        replies,
        remote,
        owner,
        abort,
        thread: Some(thread),
    }
}

pub(super) struct Ctx {
    replies: Receiver<super::Reply>,
    pub(super) window: Option<super::Window>,
    pub(super) answer: Option<super::Reply>,
    pub(super) next_window: u64,
    owner: u64,
    output_left: Rc<Cell<usize>>,
    remote: Remote,
    events: Receiver<Event>,
    abort: Arc<AtomicBool>,
    out: Sender<Request>,
    notify: Arc<dyn Fn() + Send + Sync>,
    hooks: HashSet<(String, usize)>,
    next_id: u64,
    lines: HashMap<u64, Option<String>>,
    probe: Option<([f64; 3], bool)>,
    failure: Option<String>,
    pub(super) in_hook: bool,
}

pub(super) type Shared = Rc<RefCell<Ctx>>;

impl Ctx {
    pub(super) fn say(&self, request: Request) {
        let size = format!("{request:?}").len();
        let remaining = self.output_left.get();
        if size >= remaining {
            self.output_left.set(0);
            self.abort.store(true, Ordering::Relaxed);
            return;
        }
        self.output_left.set(remaining - size);
        let _ = self.out.send(request);
        (self.notify)();
    }
}

fn state_name(snapshot: &Snapshot) -> String {
    state_label(snapshot.state())
}

fn state_label(state: Option<&State>) -> String {
    match state {
        Some(State::Idle) => "Idle",
        Some(State::Run) => "Run",
        Some(State::Hold(_)) => "Hold",
        Some(State::Jog) => "Jog",
        Some(State::Alarm) => "Alarm",
        Some(State::Door(_)) => "Door",
        Some(State::Check) => "Check",
        Some(State::Home) => "Home",
        Some(State::Sleep) => "Sleep",
        Some(State::Unknown(_)) | None => "Unknown",
    }
    .to_string()
}

fn pins_of(snapshot: &Snapshot) -> String {
    snapshot
        .status
        .as_ref()
        .map(|s| s.pins.clone())
        .unwrap_or_default()
}

fn xyz(p: [f64; 3]) -> Map {
    let mut m = Map::new();
    for (i, k) in ["x", "y", "z"].iter().enumerate() {
        m.insert((*k).into(), Dynamic::from_float(p[i]));
    }
    m
}

pub(super) fn num(v: &Dynamic) -> Result<f64, Fail> {
    v.as_float()
        .or_else(|_| v.as_int().map(|i| i as f64))
        .map_err(|t| format!("expected a number, got {t}").into())
}

fn axis(name: &str) -> Result<usize, Fail> {
    match name.to_ascii_uppercase().as_str() {
        "X" => Ok(0),
        "Y" => Ok(1),
        "Z" => Ok(2),
        _ => Err(format!("unknown axis {name:?}, use \"X\", \"Y\" or \"Z\"").into()),
    }
}

const AXES: [char; 3] = ['X', 'Y', 'Z'];

fn pump(shared: &Shared, ctx: &NativeCallContext) -> Result<(), Fail> {
    let mut calls: Vec<(&'static str, Vec<Dynamic>)> = Vec::new();
    {
        let mut c = shared.borrow_mut();
        if c.abort.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        while let Ok(event) = c.events.try_recv() {
            match event {
                Event::MacroCancelled(id) if id == c.owner => {
                    c.abort.store(true, Ordering::Relaxed);
                    c.failure = Some("stopped".into());
                }
                Event::LineDone { id, error } => {
                    c.lines.insert(id, error);
                }
                Event::Probe { mpos, hit } => {
                    c.probe = Some((mpos, hit));
                    let mut m = xyz(mpos);
                    m.insert("hit".into(), hit.into());
                    calls.push(("on_probe", vec![m.into()]));
                }
                Event::Alarm { code, text } => {
                    c.failure = Some(format!("alarm {code}: {text}"));
                    calls.push(("on_alarm", vec![(code as i64).into(), text.into()]));
                }
                Event::StateChanged { before, after } => calls.push((
                    "on_state",
                    vec![
                        state_label(before.as_ref()).into(),
                        state_label(Some(&after)).into(),
                    ],
                )),
                Event::PinsChanged { before, after } => {
                    calls.push(("on_pins", vec![before.into(), after.into()]))
                }
                Event::Message(text) => calls.push(("on_message", vec![text.into()])),
                Event::Disconnected(why) => c.failure = Some(format!("disconnected: {why}")),
                _ => {}
            }
        }
        while let Ok(reply) = c.replies.try_recv() {
            if let Some(w) = &c.window
                && w.validate_reply(&reply).is_ok()
            {
                if w.live {
                    calls.push((
                        "on_ui",
                        vec![
                            reply.button.clone().into(),
                            super::windows::reply_map(&reply).into(),
                        ],
                    ));
                } else {
                    c.answer = Some(reply);
                }
            }
        }
    }
    let nested = shared.borrow().in_hook;
    if !nested {
        for (name, args) in calls {
            let defined = shared
                .borrow()
                .hooks
                .contains(&(name.to_string(), args.len()));
            if defined {
                shared.borrow_mut().in_hook = true;
                let result = ctx.call_fn::<Dynamic>(name, args);
                shared.borrow_mut().in_hook = false;
                result.map(|_| ())?;
            }
        }
    }
    let failure = shared.borrow().failure.clone();
    match failure {
        Some(why) => Err(why.into()),
        None => Ok(()),
    }
}

pub(super) fn wait<T>(
    shared: &Shared,
    ctx: &NativeCallContext,
    seconds: f64,
    what: &str,
    mut ready: impl FnMut(&mut Ctx) -> Option<T>,
) -> Result<T, Fail> {
    if shared.borrow().in_hook {
        return Err("event hooks cannot wait".into());
    }
    if !seconds.is_finite() || !(0.0..=86400.0).contains(&seconds) {
        return Err("timeout needs 0..86400 seconds".into());
    }
    let deadline = Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|d| Instant::now().checked_add(d));
    loop {
        pump(shared, ctx)?;
        if let Some(value) = ready(&mut shared.borrow_mut()) {
            return Ok(value);
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(TICK);
    }
}

fn send(shared: &Shared, ctx: &NativeCallContext, line: String) -> Result<(), Fail> {
    if shared.borrow().in_hook {
        return Err("event hooks cannot send motion".into());
    }
    pump(shared, ctx)?;
    let id = {
        let mut c = shared.borrow_mut();
        c.next_id += 1;
        let id = c.next_id;
        if c.abort.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        c.remote.send(Command::MacroSend {
            owner: c.owner,
            id,
            line: line.clone(),
        });
        id
    };
    let error = wait(shared, ctx, LINE_TIMEOUT, &format!("'{line}'"), |c| {
        c.lines.remove(&id)
    })?;
    match error {
        Some(e) => Err(format!("'{line}' failed: {e}").into()),
        None => Ok(()),
    }
}

fn wait_idle(shared: &Shared, ctx: &NativeCallContext, seconds: f64) -> Result<(), Fail> {
    let sequence = shared.borrow().remote.snapshot().status_sequence;
    let mut since: Option<Instant> = None;
    wait(shared, ctx, seconds, "the machine to stop", |c| {
        let s = c.remote.snapshot();
        if s.status_sequence != sequence && s.state() == Some(&State::Idle) && s.in_flight == 0 {
            let at = *since.get_or_insert_with(Instant::now);
            (at.elapsed() >= IDLE_SETTLE).then_some(())
        } else {
            since = None;
            None
        }
    })
}

fn wpos(shared: &Shared) -> Result<[f64; 3], Fail> {
    shared
        .borrow()
        .remote
        .snapshot()
        .wpos
        .ok_or_else(|| "the work position is not known yet".into())
}

fn probe(
    shared: &Shared,
    ctx: &NativeCallContext,
    name: &str,
    distance: f64,
    feed: f64,
) -> Result<Map, Fail> {
    let i = axis(name)?;
    if !distance.is_finite() || !feed.is_finite() || distance == 0.0 || feed <= 0.0 {
        return Err("probe needs a distance and a positive feed".into());
    }
    wait_idle(shared, ctx, IDLE_TIMEOUT)?;
    if shared
        .borrow()
        .remote
        .snapshot()
        .settings
        .get(&13)
        .map(String::as_str)
        != Some("0")
    {
        return Err("probing requires millimetre status reports ($13=0)".into());
    }
    let start = wpos(shared)?;
    shared.borrow_mut().probe = None;
    let target = start[i] + distance;
    send(
        shared,
        ctx,
        format!("G21 G90 G94 G38.2 {}{target:.4} F{feed}", AXES[i]),
    )?;
    let (mpos, hit) = wait(shared, ctx, 5.0, "the probe result", |c| c.probe.take())?;
    if !hit {
        return Err("the probe made no contact".into());
    }
    wait_idle(shared, ctx, IDLE_TIMEOUT)?;
    let wco = shared
        .borrow()
        .remote
        .snapshot()
        .wco
        .ok_or("the work offset is not known yet")?;
    let mut m = xyz([0, 1, 2].map(|k| mpos[k] - wco[k]));
    m.insert("hit".into(), true.into());
    Ok(m)
}

fn run(
    source: &str,
    remote: Remote,
    events: Receiver<Event>,
    abort: Arc<AtomicBool>,
    out: Sender<Request>,
    notify: Arc<dyn Fn() + Send + Sync>,
    session: (u64, Receiver<super::Reply>),
) -> Result<(), String> {
    let (owner, replies) = session;
    let output_left = Rc::new(Cell::new(1_048_576));
    let shared: Shared = Rc::new(RefCell::new(Ctx {
        output_left: output_left.clone(),
        replies,
        window: None,
        answer: None,
        next_window: 0,
        owner,
        remote,
        events,
        abort: abort.clone(),
        out: out.clone(),
        notify: notify.clone(),
        hooks: HashSet::new(),
        next_id: 0,
        lines: HashMap::new(),
        probe: None,
        failure: None,
        in_hook: false,
    }));

    let mut engine = Engine::new();
    engine.disable_symbol("eval");
    engine.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    engine.set_max_operations(10_000_000);
    engine.set_max_call_levels(32);
    engine.set_max_string_size(16_384);
    engine.set_max_array_size(1024);
    engine.set_max_map_size(128);
    engine.set_max_expr_depths(64, 32);
    {
        let abort = abort.clone();
        engine.on_progress(move |_| {
            abort
                .load(Ordering::Relaxed)
                .then(|| Dynamic::from("stopped"))
        });
    }
    {
        let s = shared.clone();
        engine.on_print(move |text| s.borrow().say(Request::Log(text.into())));
    }
    {
        let s = shared.clone();
        engine.on_debug(move |text, _, position| {
            s.borrow().say(Request::Log(format!("{position}: {text}")))
        });
    }
    register(&mut engine, &shared);
    super::windows::register(&mut engine, &shared);

    let source = format!("{source}\nfn __ttycnc_finish() {{ wait_idle(); }}");
    let ast = engine.compile(&source).map_err(|e| e.to_string())?;
    let hooks: HashSet<(String, usize)> = ast
        .iter_functions()
        .map(|f| (f.name.to_string(), f.params.len()))
        .collect();
    let has_main = hooks.contains(&("main".to_string(), 0));
    shared.borrow_mut().hooks = hooks;
    let mut scope = Scope::new();
    let result = if has_main {
        engine
            .call_fn_with_options::<Dynamic>(
                CallFnOptions::new().eval_ast(true),
                &mut scope,
                &ast,
                "main",
                (),
            )
            .map(|_| ())
    } else {
        engine.run_ast_with_scope(&mut scope, &ast)
    };
    let result = result.and_then(|()| {
        engine.call_fn_with_options::<()>(
            CallFnOptions::new().eval_ast(false),
            &mut scope,
            &ast,
            "__ttycnc_finish",
            (),
        )
    });
    result.map_err(|e| match *e {
        _ if output_left.get() == 0 => "macro output limit exceeded (1 MiB per run)".into(),
        EvalAltResult::ErrorTerminated(..) => "stopped".to_string(),
        _ if abort.load(Ordering::Relaxed) => "stopped".to_string(),
        e => e.to_string(),
    })
}

fn sleep(shared: &Shared, ctx: &NativeCallContext, seconds: f64) -> Result<(), Fail> {
    if !seconds.is_finite() || !(0.0..=86400.0).contains(&seconds) {
        return Err("sleep needs 0..86400 seconds".into());
    }
    let until = Instant::now() + Duration::from_secs_f64(seconds);
    wait(shared, ctx, seconds + 1.0, "sleep", |_| {
        (Instant::now() >= until).then_some(())
    })
}

fn register(engine: &mut Engine, shared: &Shared) {
    let s = shared.clone();
    engine.register_fn("send", move |ctx: NativeCallContext, line: &str| {
        send(&s, &ctx, line.to_string())
    });
    let s = shared.clone();
    engine.register_fn("wait_idle", move |ctx: NativeCallContext| {
        wait_idle(&s, &ctx, IDLE_TIMEOUT)
    });
    let s = shared.clone();
    engine.register_fn(
        "wait_idle",
        move |ctx: NativeCallContext, seconds: Dynamic| wait_idle(&s, &ctx, num(&seconds)?),
    );
    for integer in [true, false] {
        let s = shared.clone();
        if integer {
            engine.register_fn("sleep", move |ctx: NativeCallContext, seconds: i64| {
                sleep(&s, &ctx, seconds as f64)
            });
        } else {
            engine.register_fn("sleep", move |ctx: NativeCallContext, seconds: f64| {
                sleep(&s, &ctx, seconds)
            });
        }
    }
    let s = shared.clone();
    engine.register_fn(
        "probe",
        move |ctx: NativeCallContext, name: &str, distance: Dynamic, feed: Dynamic| {
            probe(&s, &ctx, name, num(&distance)?, num(&feed)?)
        },
    );
    let s = shared.clone();
    engine.register_fn(
        "probe_z",
        move |ctx: NativeCallContext, distance: Dynamic, feed: Dynamic| {
            probe(&s, &ctx, "Z", num(&distance)?, num(&feed)?)
        },
    );
    let s = shared.clone();
    engine.register_fn(
        "set_zero",
        move |ctx: NativeCallContext, name: &str, value: Dynamic| -> Result<(), Fail> {
            let i = axis(name)?;
            wait_idle(&s, &ctx, IDLE_TIMEOUT)?;
            let value = num(&value)?;
            if !value.is_finite() {
                return Err("zero must be finite".into());
            }
            let line = format!("G10 L20 P0 {}{value:.4}", AXES[i]);
            send(&s, &ctx, line)
        },
    );
    let s = shared.clone();
    engine.register_fn("wpos", move || wpos(&s).map(xyz));
    let s = shared.clone();
    engine.register_fn("mpos", move || -> Result<Map, Fail> {
        s.borrow()
            .remote
            .snapshot()
            .mpos
            .map(xyz)
            .ok_or_else(|| "the machine position is not known yet".into())
    });
    let s = shared.clone();
    engine.register_fn("state", move || state_name(&s.borrow().remote.snapshot()));
    let s = shared.clone();
    engine.register_fn("pins", move || pins_of(&s.borrow().remote.snapshot()));
    let s = shared.clone();
    engine.register_fn("msg", move |text: &str| {
        s.borrow().say(Request::Message(text.to_string()))
    });
    let s = shared.clone();
    engine.register_fn("stop", move || -> Result<(), Fail> {
        let c = s.borrow();
        c.remote.send(Command::Stop);
        c.abort.store(true, Ordering::Relaxed);
        Err("stopped".into())
    });
}
