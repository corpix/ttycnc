fn coordinate(p, axis) {
    if axis == "X" { p.x } else { p.y }
}

fn move_axis(axis, target, feed) {
    send(`G90 G1 ${axis}${target} F${feed}`);
    wait_idle();
    if pins().contains("P") { throw "Probe did not release; stop and check clearance"; }
}

fn touch_wall(axis, direction, settings) {
    let start = coordinate(wpos(), axis);
    let first = probe(axis, direction * settings.travel, settings.feed);
    let first_contact = coordinate(first, axis);
    let clearance = min(settings.retract, abs(first_contact - start));
    if clearance < 0.05 { throw "Started too close to the wall; reposition nearer the center"; }
    move_axis(axis, first_contact - direction * clearance, settings.feed);
    let second = probe(axis, direction * (clearance + 0.5), settings.slow);
    move_axis(axis, start, settings.feed);
    coordinate(second, axis)
}

fn main() {
    let setup = window("Circle center");
    setup.text("Inside a circular bore only. Place the 3D probe tip near its center at measuring depth. Z stays fixed.");
    setup.number("travel", "Max seek per wall", 25.0, #{ unit: "mm", min: 0.5, max: 200.0, step: 1.0 });
    setup.number("feed", "First / return feed", 100.0, #{ unit: "mm/min", min: 1.0, max: 300.0, step: 10.0 });
    setup.number("slow", "Second feed", 20.0, #{ unit: "mm/min", min: 1.0, max: 100.0, step: 1.0 });
    setup.number("retract", "Retouch clearance", 1.0, #{ unit: "mm", min: 0.1, max: 10.0, step: 0.1 });
    setup.check("zero", "Set XY work zero at center", false);
    setup.readout("Probe pin", "pins.probe");
    setup.buttons(["Find center", "Cancel"]);
    let r = ask(setup);
    if r.button != "Find center" { return; }
    if pins().contains("P") { throw "Probe is already touching; reposition nearer the center"; }
    if r.slow > r.feed { throw "Second feed must not exceed first feed"; }

    let live = window("Finding circle center");
    live.text("X- wall: first and second touch");
    live.row();
    live.readout("X", "wpos.x");
    live.readout("Y", "wpos.y");
    live.end();
    live.readout("Probe", "pins.probe");
    live.progress(0.0);
    live.buttons(["Abort"]);
    live.open();

    send("G21 G90 G94 M5");
    let left = touch_wall("X", -1.0, r);
    live.progress(0.25);
    live.set(0, "X+ wall: first and second touch");
    let right = touch_wall("X", 1.0, r);
    let cx = (left + right) / 2.0;
    move_axis("X", cx, r.feed);
    live.progress(0.5);
    live.set(0, "Y- wall: first and second touch");
    let bottom = touch_wall("Y", -1.0, r);
    live.progress(0.75);
    live.set(0, "Y+ wall: first and second touch");
    let top = touch_wall("Y", 1.0, r);
    let cy = (bottom + top) / 2.0;
    move_axis("Y", cy, r.feed);
    if r.zero {
        set_zero("X", 0.0);
        set_zero("Y", 0.0);
        wait_idle();
    }
    live.progress(1.0);
    live.close();
    msg(`Circle center found at X${cx}, Y${cy} mm in the original work coordinates. Z unchanged.`);
    if r.zero { msg("XY work zero set at the center."); }
}

fn on_ui(id, values) {
    if id == "Abort" { stop(); }
}

fn on_alarm(code, text) {
    msg(`Circle probing failed: alarm ${code}, ${text}`);
}
