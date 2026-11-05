# ttycnc

ttycnc is a small control panel for CNC machines that run Grbl. It talks to the
machine over USB serial: you jog the spindle around, set the work zero, open a
G-code file and run it, with feed hold, stop and overrides at hand.

It is made for tiny screens and a keyboard. The target is a PocketC.H.I.P.
(480x272 screen, small keyboard) attached to a Two Trees TTC450 desktop CNC, so
the machine can be driven without a laptop next to it. It should work with any
Grbl 1.1 machine and any Linux box with X11 and OpenGL ES 2.0.

**Only metric units are supported:** millimetres and millimetres per minute.
Use G21 programs and configure Grbl for G21 mode and `$13=0` (millimetre
reports), including its startup blocks. Inch G-code (G20) is rejected before
sending; regenerate or convert the program to metric, including coordinates
and feed rates. Changing just G20 to G21 does not convert the program.

The shared validation engine applies this restriction to files, macro commands
and controller configuration. A blocking failure cannot be overridden with
“Start anyway.” An incompatible controller shows an Invalid status and a
message on Device; motion is disabled and its position readouts are hidden.
Configure the controller with another serial tool while ttycnc is disconnected,
then reconnect. ttycnc does not change controller settings automatically.

## Screens

| | |
|---|---|
| ![Jog](doc/screenshots/jog.png) | ![Files](doc/screenshots/files.png) |
| **Jog**: position, step size, jog pad, home, unlock, work zero. | **Files**: pick a file, see its size, run time and anything Grbl would reject. |
| ![Run](doc/screenshots/run.png) | ![View](doc/screenshots/view.png) |
| **Run**: progress, time left, hold, stop, spindle toggle and overrides. | **View**: the toolpath from the top, a side or in isometric, what is already cut, where the tool is. |
| ![Macros](doc/screenshots/macros.png) | ![Device](doc/screenshots/device.png) |
| **Macros**: built-in and custom machine routines. | **Device**: serial connection, jog and spindle settings. |

A Macros screen beside Files runs built-in and custom Rhai macros, including
Probe Z with a touch plate and Circle center for a 3D probe inside a bore.
Built-in and User picker tabs sit beside the machine status. Macros can describe
forms and live windows and react to machine events. See [Macros](doc/macros.md)
for installation, the scripting API and probe behaviour.

A Device screen picks the serial port and holds the jog settings.

## Using it

```console
$ ttycnc                          # connects to the only /dev/ttyUSB* or /dev/ttyACM*
$ ttycnc --port /dev/ttyUSB0 --dir ~/gcode
$ ttycnc --port Simulator         # a simulated machine, nothing moves
```

Everything is on the keyboard, and the buttons are large enough for a finger.
The keys you need most:

| key                 | what it does                                   |
|---------------------|------------------------------------------------|
| Tab                 | next screen                                    |
| arrows, PgUp/PgDn   | jog X/Y, Z by one step (hold Shift to keep moving) |
| 1-9                 | step size                                      |
| 0                   | set work zero here                             |
| h, u                | home, unlock after an alarm                    |
| Enter               | open a file, start the job                     |
| Space               | feed hold / resume                             |
| Esc                 | stop                                           |
| [ ]                 | feed override on Run, zoom on View             |
| p                   | toggle spindle on Run while idle (set speed)   |
| t b l r i, v        | View from top, bottom, left, right, isometric; next view |
| w a s d, c          | pan the View (or drag it), center on the spindle |

Settings live in `~/.config/ttycnc/ttycnc.conf`.

The spindle button shows Grbl's reported Off/CW/CCW state. While idle, it
sends M3 with the spindle rpm set on Device (`spindle_rpm`, capped at Grbl's
$30), or M5. It is refused in laser mode ($32=1) and disabled during jobs and
macros. Files without M3/M4 show a warning so you can add a spindle start and
speed or start it manually.

## How it treats the machine

- G-code is streamed as fast as Grbl's input buffer allows, so short arc
  segments do not stall.
- Stop first holds the feed and waits until the machine stands still, then
  resets Grbl, so the position is not lost. If the machine does not settle, it
  asks before resetting.
- An error in the middle of a job pauses it and asks whether to go on.
- G-code validation checks syntax, supported controller words and codes, line
  lengths, feed availability and arc geometry. Some controller errors still
  require Grbl check mode or execution to detect. See [Validation](doc/validation.md).
- The work position is read from Grbl's reports; settings are never rewritten
  to get it.

## Building

Development uses nix.

```console
$ nix develop
$ just test
$ just build-armv7l     # the PocketC.H.I.P. build
$ just screenshots     # refresh README screenshots with the simulator
```

The tests run against a Grbl simulator built into ttycnc, the same one
`--port Simulator` uses.
