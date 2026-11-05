# Repository Guidelines

These are the shared project instructions for automated coding agents.

## Working Method

- Before changing code, trace the affected behavior end to end and inspect the
  nearest complete analogue in the crate. Match its naming, module placement,
  error handling, and test style.
- Make the smallest coherent change that completes the requested behavior.
  Keep unrelated refactors and cleanup out of the change.
- Ask before choosing an approach that changes how the controller talks to the
  machine: streaming, feed hold, reset, alarm handling, or anything else that
  can move the spindle.

## Writing

- Say what goes wrong and what to do instead. Keep it short.
- Comments only for what the code cannot say; the reasoning behind a change
  belongs in the commit message.

## UI

- No rounded corners. `style::apply` sets every corner radius to zero;
  widgets with their own radius (e.g. `ProgressBar`) get `.corner_radius(0)`,
  and custom painting uses `CornerRadius::ZERO`.

## Environment

- Development runs under nix: `nix develop` gives the toolchain, `just` the tasks.
- `just fmt` formats everything, `just lint` must pass before a commit.
- The target is armv7l (NextThing CHIP); build it with `just build-armv7l`.
