# ttycnc

ttycnc is a small control panel for CNC machines that run Grbl. It talks to the
machine over USB serial: you jog the spindle around, set the work zero, open a
G-code file and run it, with feed hold, stop and overrides at hand.

It is made for tiny screens and a keyboard. The target is a PocketC.H.I.P.
(480x272 screen, small keyboard) attached to a Two Trees TTC450 desktop CNC, so
the machine can be driven without a laptop next to it. It should work with any
Grbl 1.1 machine and any Linux box with X11 and OpenGL ES 2.0.

## Screens

| | |
|---|---|
| ![Jog](doc/screenshots/jog.png) | ![Files](doc/screenshots/files.png) |
| **Jog**: position, step size, jog pad, home, unlock, work zero. | **Files**: pick a file, see its size, run time and anything Grbl would reject. |
| ![Run](doc/screenshots/run.png) | ![View](doc/screenshots/view.png) |
| **Run**: progress, time left, hold, stop, feed and spindle overrides. | **View**: the toolpath from the top, a side or in isometric, what is already cut, where the tool is. |

A Macros screen beside Files runs built-in and custom Rhai macros, including
Probe Z with a touch plate and optional slow second touch. Macros can describe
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
| t b l r i, v        | View from top, bottom, left, right, isometric; next view |
| w a s d, c          | pan the View (or drag it), center on the spindle |

Settings live in `~/.config/ttycnc/ttycnc.conf`.

## How it treats the machine

- G-code is streamed as fast as Grbl's input buffer allows, so short arc
  segments do not stall.
- Stop first holds the feed and waits until the machine stands still, then
  resets Grbl, so the position is not lost. If the machine does not settle, it
  asks before resetting.
- An error in the middle of a job pauses it and asks whether to go on.
- The work position is read from Grbl's reports; settings are never rewritten
  to get it.

## Building

Development uses nix.

```console
$ nix develop
$ just test
$ just build-armv7l     # the PocketC.H.I.P. build
```

The tests run against a Grbl simulator built into ttycnc, the same one
`--port Simulator` uses.
