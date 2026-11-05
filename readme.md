# ttycnc

CNC controller for Grbl, made for small screens like the 480x272 PocketCHIP.
It streams G-code to Grbl 1.1 by character counting, jogs, sets work zero,
homes, and runs jobs with feed hold, stop and overrides. Everything works from
the keyboard; touch works too.

## usage

```console
$ ttycnc                      # connects to the only /dev/ttyUSB* or /dev/ttyACM*
$ ttycnc --port /dev/ttyUSB0 --dir ~/gcode
$ ttycnc --port Simulator     # simulated Grbl, no machine needed
$ ttycnc --windowed           # not fullscreen, for development
```

Settings (port, jog step sizes and feeds, start directory) are kept in
`$XDG_CONFIG_HOME/ttycnc/ttycnc.conf` and can be changed on the Device screen.

## keys

| where    | key                     | action                                  |
|----------|-------------------------|-----------------------------------------|
| anywhere | Tab, Shift+Tab          | next, previous screen                   |
| anywhere | Space                   | feed hold / resume                      |
| anywhere | Esc                     | stop (asks first while a job runs)      |
| Jog      | arrows                  | jog X and Y by one step                 |
| Jog      | PgUp/PgDn, = and -      | jog Z by one step                       |
| Jog      | Shift + jog key         | jog while the key is held               |
| Jog      | 1-9                     | step size                               |
| Jog      | 0, x, y, z              | work zero on all axes, on one axis      |
| Jog      | g                       | go to work zero                         |
| Jog      | h, u, r, k              | home, unlock, soft reset, check mode    |
| Files    | Up/Down, PgUp/PgDn      | select                                  |
| Files    | Enter, Backspace        | open folder or load file, parent folder |
| Run      | Enter or s              | start the loaded file                   |
| Run      | [ ]                     | feed override -10% / +10%               |
| Run      | ; '                     | spindle override -10% / +10%            |
| Run      | 1 2 3                   | rapid override 25 / 50 / 100%           |
| Run      | \                       | reset all overrides                     |
| View     | jog keys, 1-9, Shift    | jog as on the Jog screen                |
| View     | ] [ \                   | zoom in, zoom out, fit the whole file   |
| Device   | Up/Down, Enter, d       | select port, connect, close             |
| dialogs  | Enter, Esc              | the choices named on the buttons        |

The View screen draws the loaded file from above: rapids dim, cuts light,
lines Grbl has already acknowledged green, the work origin as a yellow cross
and the tool as a red marker (hollow when it is outside the drawing). Zoomed
in, the view stays centered on the tool; the buttons in its corner, the mouse
wheel and a pinch zoom too.

The Device screen lists serial ports as they appear and disappear, plus the
simulator. While connecting it shows the phase and the last lines exchanged
with the controller, and warns when another program has the port open.

On the touch pad, a tap jogs one step and holding a direction for 0.4 s jogs
until it is released.

## how it drives the machine

- Lines are sent while they fit Grbl's 127 byte receive buffer; `ok` and
  `error:N` acknowledge a line, `ALARM:N` never does.
- An `error:N` during a job holds the machine and asks to resume or stop.
- Stop and soft reset during motion send a feed hold, wait for `Hold:0` or
  `Idle`, then reset and read the position back. If the machine does not settle
  within 3 s, ttycnc shows what it reports and asks before resetting.
- Continuous jogs keep a few short `$J` increments queued and send jog cancel
  once they are all acknowledged.
- Work position comes from the `WCO` reports; `$10` is never written.

## development

```console
$ nix develop
$ just fmt
$ just lint
$ just test
$ just build-armv7l
```

The tests run the engine against the simulator in `src/sim`. To look at the UI
without a screen:

```console
$ Xvfb :91 -screen 0 480x272x24 &
$ DISPLAY=:91 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=softpipe \
    MESA_GLES_VERSION_OVERRIDE=2.0 cargo run -- --port Simulator
```
