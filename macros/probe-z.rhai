fn main() {
    let setup = window("Probe Z");
    setup.text("Place a wired touch plate below the tool. All values are mm and mm/min.");
    setup.number("plate", "Plate height", 10.0, #{ unit: "mm", min: 0.0, max: 100.0, step: 0.01 });
    setup.number("travel", "Maximum travel", 20.0, #{ unit: "mm", min: 0.1, max: 200.0, step: 1.0 });
    setup.number("feed", "First feed", 100.0, #{ unit: "mm/min", min: 1.0, max: 500.0, step: 10.0 });
    setup.number("slow", "Second feed", 20.0, #{ unit: "mm/min", min: 1.0, max: 100.0, step: 1.0 });
    setup.number("retract", "Retract", 2.0, #{ unit: "mm", min: 0.5, max: 20.0, step: 0.5 });
    setup.check("twice", "Two touches", true);
    setup.readout("Probe pin", "pins.probe");
    setup.buttons(["Probe", "Cancel"]);
    let r = ask(setup);
    if r.button != "Probe" { return; }
    if pins().contains("P") { throw "Probe is already touching; move clear before probing"; }
    if r.twice && r.slow > r.feed { throw "Second feed must not exceed first feed"; }

    let live = window("Probing Z");
    live.text("First touch");
    live.row();
    live.readout("Z", "wpos.z");
    live.readout("Probe", "pins.probe");
    live.end();
    live.progress(0.0);
    live.buttons(["Abort"]);
    live.open();

    send("G21 G90 G94 M5");
    let p = probe_z(-r.travel, r.feed);
    live.progress(0.4);
    if r.twice {
        send(`G91 G0 Z${r.retract}`);
        wait_idle();
        if pins().contains("P") { throw "Probe did not release after retracting"; }
        live.set(0, "Second touch");
        p = probe_z(-(r.retract + 1.0), r.slow);
    }
    live.progress(0.8);
    let here = wpos();
    set_zero("Z", r.plate + here.z - p.z);
    send(`G91 G0 Z${r.retract}`);
    send("G90");
    wait_idle();
    live.progress(1.0);
    live.close();
    msg(`Probe Z complete: plate ${r.plate} mm. G21 G90 G94, spindle off.`);
}

fn on_ui(id, values) {
    if id == "Abort" { stop(); }
}

fn on_alarm(code, text) {
    msg(`Probe failed: alarm ${code}, ${text}`);
}
