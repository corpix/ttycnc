# Validation

`validation::Validator` runs independent `Rule` implementations over three
input types: parsed G-code blocks, individual commands, and controller settings
plus parser state. Each rule returns `Finding` values with a severity and a
blocking flag. `Validator::add` registers another rule without changing the UI
or machine engine.

`Program::parse` uses the default validator; `parse_with_validator` accepts a
configured validator. Dialect diagnostics join rule findings in the same
pipeline. The parser and motion interpreter also contribute syntax and geometry
issues. Source line numbers are preserved on program issues.

Warnings and ordinary errors retain the existing review and “Start anyway”
behaviour. Blocking findings prevent startup. The machine engine independently
validates program lines and individual commands, including macro submissions,
so callers cannot bypass policy by omitting or clearing the program's issues.
Controller validation runs when settings and parser state arrive; its cached
result gates motion and the publication of position/feed readouts.

## Existing checks

- The lexer checks words, numeric syntax and comments and normalizes lines.
- The Grbl dialect checks supported letters, G/M codes and controller line
  length. These describe what Grbl supports, independently of application
  policy.
- The motion interpreter diagnoses missing feed rates and invalid arcs and
  warns about constructs it cannot reliably preview, including coordinate
  changes and some machine-coordinate moves.
- The engine checks readiness, job/macro ownership and input-buffer capacity.
  Grbl remains responsible for its own modal-group conflicts, machine limits,
  alarm conditions and other execution-time errors.

This is not a complete offline implementation of Grbl's parser. Ordinary
errors may still be reviewed and sent; a blocking policy failure may not.

## Metric-only policy

`MetricOnly` is one rule on top of the general engine. It rejects:

- G20 inch mode in files, direct commands, macro commands, `$J` jog payloads
  and `$N` startup-block writes;
- writes that enable inch reports through `$13`;
- controllers whose settings do not confirm `$13=0` or whose `$G` report does
  not confirm G21 mode.

Comments mentioning G20, coordinate values of 20, and valid G21 code are
accepted. The rule does not rewrite G-code or controller settings. Convert all
inch coordinates and feeds to metric before submitting a program.

The independent single-line rule rejects control characters that could inject
additional commands through a raw system command. Stop, hold, reset and
connection controls remain available when controller validation fails.
