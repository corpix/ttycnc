# Macros

The Macros tab is beside Files. Select a macro with the arrows, then press
Enter or Run. The Built-in and User tabs sit beside the machine status at the
top; b and u select them. F5 refreshes user files. Output and errors stay in
the run log.

Probe Z and Circle center are built in. Put your own `.rhai` and `.nc` files in
`~/.config/ttycnc/macros/`. With `XDG_CONFIG_HOME` or `--config`, the macros
directory is beside the selected config file. Scripts are limited to 256 KiB.
NC files use the ordinary job runner, including its issue confirmation.

## Probe Z

Place a connected touch plate below the tool and enter its measured height,
maximum downward travel, feed rates and retract distance. The second touch is
optional. The macro stops the spindle, probes downward, retracts, makes a slow
second touch, sets Z in the active work coordinate system, then retracts again.
It accounts for travel after contact when setting zero. X and Y are untouched.

The probe must start clear and release between touches. A miss or alarm ends
the macro without setting zero. Probe setup Cancel makes no moves. Esc and the
live Abort button use feed hold followed by reset after the machine settles.

All settings are mm or mm/min. Successful completion leaves G21, G90 and G94
active with the spindle off. Probe helpers require Grbl's millimetre report
setting (`$13=0`); the shared validator enforces metric-only G-code and
controller configuration for every macro. Macros do not change controller
settings to satisfy validation. The UI simulator has
no contact surface by default, so probing there demonstrates a miss. The
integration tests configure a surface and exercise successful probing.

## Circle center

Use this with a calibrated 3D touch probe **inside a circular bore**, with the
spindle stopped and the tip roughly centered at the required measuring depth.
It does not probe an outside boss or search for the bore in Z. Z stays fixed
throughout the operation. Check that the stylus, shaft and probe body have
clearance at that depth.

Enter the maximum seek distance per wall, first/return feed, slower second
feed and retouch clearance. The macro probes X- and X+, moves to their midpoint,
then probes Y- and Y+ and moves to that midpoint. Every wall gets a slow second
touch. Returning along the previously probed path keeps the return moves inside
the bore; retouch clearance is capped at the distance just probed. All return
and centering moves use the configured feed, not rapid motion.

The midpoint calculation cancels a symmetric probe-tip radius, so no tip
diameter is needed. It reports the center, not the bore diameter. Accuracy
still depends on probe calibration, directional repeatability and the bore
being circular. The initial position need not be exactly centered.

The macro finishes at the center and reports it in the original work
coordinates. **Set XY work zero at center** is optional and off by default;
when enabled, it changes only X and Y in the active work coordinate system.
Successful completion leaves G21 G90 G94 active and the spindle off.

Setup Cancel makes no moves. Esc and Abort use the normal stop path. A missed
touch, alarm, or probe that fails to release ends the macro; it does not set
work zero or attempt an automatic recovery move. Reposition and check the
probe before trying again.

See [probe-circle.rhai](../macros/probe-circle.rhai) for the complete script.
The simulator tests use a cylindrical contact surface and check an off-center
start, nonzero work offsets, optional XY zero, cancellation and a missed wall.

## Writing a script

```rhai
const DISTANCE = 5.0;

fn main() {
    if ask("Move X by 5 mm?", ["Move", "Cancel"]) != "Move" { return; }
    send(`G21 G91 G1 X${global::DISTANCE} F100`);
    send("G90");
    wait_idle();
    let p = wpos();
    print(`X is ${p.x}`);
}

fn on_alarm(code, text) {
    msg(`Alarm ${code}: ${text}`);
}
```

A script may define `main()` or execute at top level. Top-level constants used
inside a function need `global::NAME`. Interpreter errors include the script
line; the run log supplies the file name.

Macros run on a separate thread. The engine reserves the machine for one
macro and rejects competing jobs, macros and manual moves. Normal completion
waits for idle before releasing it. Esc, Stop, errors and timeouts stop through
the existing engine path. Hold and Resume remain available on the tab bar.
The UI stays responsive while scripts compute or wait.

Scripts have no filesystem module imports, serial access or dynamic `eval`.
Limits include 10 million interpreter operations, 32 call levels, 16 KiB
strings, 1024-element arrays, 128-entry maps and 1 MiB of total output per run. These are resource limits for
extension scripts, not a substitute for reviewing motion commands.

### Machine functions

| Function | Result and behaviour |
|---|---|
| `send(line)` | Queue one line through the engine and wait for Grbl's acknowledgement. An acknowledgement does not mean motion has finished. Timeout: 600 seconds. |
| `wait_idle()` / `wait_idle(seconds)` | Wait for a fresh idle report, no unacknowledged bytes, and 300 ms of idle. Default timeout: 600 seconds. |
| `sleep(seconds)` | Interruptible delay; machine and UI events are serviced during it. |
| `probe(axis, distance, feed)` | Probe X, Y or Z by a signed distance from the current work position. Selects G21 G90 G94 and uses G38.2. Returns `{x, y, z, hit}` in work coordinates after the machine settles. A miss fails. |
| `probe_z(distance, feed)` | Z shorthand for `probe`. |
| `set_zero(axis, value)` | Wait for idle, then issue G10 L20 P0 for the selected axis in millimetres. |
| `wpos()` / `mpos()` | Latest reported position as `{x, y, z}`. Fails if unknown. |
| `state()` | Latest state name, such as `Idle`, `Run`, `Hold`, `Door`, or `Alarm`. |
| `pins()` | Latest Grbl pin string; `P` means the probe input is active. |
| `msg(text)` / `print(text)` | Write to the macro log. |
| `stop()` | Stop the machine and terminate the macro. |

Timeouts and sleep durations must be finite and between 0 and 86400 seconds.
A probe waits up to 600 seconds for acknowledgement and 5 seconds for its probe
report. A blocking window times out after an hour.

### Event hooks

Define only the functions you need:

```rhai
fn on_state(before, after) { print(`${before} -> ${after}`); }
fn on_pins(before, after) { print(`Pins: ${after}`); }
fn on_probe(p) { print(`Machine Z at contact: ${p.z}`); }
fn on_alarm(code, text) { msg(text); }
fn on_message(text) { print(text); }
fn on_ui(button, values) { if button == "Abort" { stop(); } }
```

Hooks run on the script thread when it services events, including during
`send`, probes, idle waits, sleep and blocking windows. They do not interrupt
arbitrary computation. A monitoring loop should call `sleep(0.1)` to service
events and yield the CPU. State and pin events preserve transitions reported
by Grbl; a physical pulse between status reports cannot be observed.

`on_probe` receives machine coordinates and `hit`; the probe function returns
work coordinates. `on_ui` receives the button label and a map of field values,
including `button`. Keep hooks short: log, update a live window, or stop.
Sending motion or entering another wait from hooks is rejected. Hooks are not re-entered recursively.

### Windows

Scripts describe windows; ttycnc draws them. There is one visible macro window
at a time. Open another window to show the next page of a workflow. Tab and
Shift-Tab move between controls, Enter activates buttons, and Esc stops the
macro. The form scrolls on a small screen while its buttons remain visible.

```rhai
let w = window("Setup");
w.text("Place the plate below the tool.");
w.number("plate", "Plate height", 24.36,
         #{ unit: "mm", min: 0.0, max: 50.0, step: 0.01 });
w.choice("touches", "Touches", ["1", "2"], "2");
w.check("enabled", "Set work zero", true);
w.readout("Z", "wpos.z");
w.buttons(["Probe", "Cancel"]);
let r = w.show();
if r.button == "Probe" { print(r.plate); }
```

`ask(text, buttons)` returns the chosen label. `ask(w)` is equivalent to
`w.show()` and returns the field map. Numeric bounds, choice membership and
field types are validated before the script receives a reply. Field IDs must
be distinct and cannot be `button`.

For live progress, use `w.open()` instead of `show()`. Button presses reach
`on_ui`. `w.progress(0.5)` updates progress, `w.set(0, "Second touch")` updates
the text widget at zero-based index 0, and `w.close()` closes the window.
Set up widgets before opening; call `open()` again to publish structural
changes. All windows close when their macro ends.

Use `w.row()` or `w.column()` followed by widgets and `w.end()` for nested
layouts. The default layout is a column. Layout nesting is limited to four
levels and windows to 64 widgets. Choices and button rows accept 1–16 distinct
labels. A progress value must be between 0 and 1.

Readouts are updated by the host at 5 Hz without invoking script code:
`wpos.x`, `wpos.y`, `wpos.z`, `mpos.x`, `mpos.y`, `mpos.z`, `state`, `pins.probe`,
and `feed`. Invalid layouts, readout names or numeric options fail with the
calling script line.

The complete built-in example is [probe-z.rhai](../macros/probe-z.rhai).
