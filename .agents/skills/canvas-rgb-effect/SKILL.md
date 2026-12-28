---
name: canvas-rgb-effect
description: Write, port or fix a canvas-rgb effect (a SignalRGB-format HTML effect). Use this when asked to create a new effect, to port a SignalRGB effect to canvas-rgb, to install an effect into the effects folder, or to fix an effect that does not run, does not move, or is one flat color.
---

# Writing a canvas-rgb effect

An effect is one HTML file in the SignalRGB format. canvas-rgb runs it in an embedded
JavaScript engine with a Canvas 2D context written in Rust. No browser is involved.

The command is `canvas-rgb`. If the terminal does not find it, run `canvas-rgb-cli.exe` in the
install folder: it sits two folders above this file.

## Rules that always hold

The computer, its fans and its lights belong to the person. Make each change below only on their
yes in this conversation.

- Lights. These show at once: `scenes set`, `effects activate`, `effects draft set`,
  `effects draft clear`, `output`, `lights flash`, `devices identify`, `devices driver`,
  `chains setup`. Put back what they had when you are done.
- Fans cool the PC. `fans set`, `fans profile`, `fans hot`, `fans availability`,
  `fans gpu-without-board` and a `fans profile-save` over the active profile need their yes for
  that exact change.
- Never start or answer the fan test (`fans test`): only the person at the PC can hear and see the
  fans. `fans test cancel` is safe.
- These change the app at once and have no undo. Read the old value first, so that you can put it
  back: `settings set`, `devices zone`, `devices white-balance`, `lights edit`, `lights delete`,
  `scenes group`, `scenes order`, `scenes rename`, `effects defaults`, `effects edit`,
  `effects favorite`, `chains setup`, `displays set`, `displays value`, `displays delete`,
  `peripherals set`, `peripherals access`, `peripherals create-profile`, `audio set`, `config import`, `faults`, `setup`.
- The app itself: `quit`, `safe-start`, `update` and `rollback` stop or restart it. Never run
  them unless asked. `rollback --dry-run` starts nothing and may be run freely.
- Ask before `devices list --rescan`. Use `peripherals show --fresh` only when the values you
  have are in doubt.
- `audio test start --listen` opens a microphone, and `diag fail-sensor` makes the fans treat a
  sensor as failed. Run them only when asked, and end them after: `audio test stop`,
  `diag fail-sensor <source> --clear`.
- Make everything you create under one run id, passed as `--run <run>`. Use `--dry-run` first
  where a command has it. Use `--force` only when they say so.
- Never read the API token file and never call the local API yourself. The command line does
  both.

## 1. Read the guide first

https://iamchumby.github.io/canvas-rgb/docs/effects.md is the reference. It holds the file
format, every property type, the list of supported JavaScript and Canvas 2D calls, the list of
what is **not** supported, and a complete worked example. If you cannot open it, say so, keep to
the rules in step 2, and let the check in step 3 find the rest.

Read it before writing anything. Do not guess at a call: the runtime supports a
specific set, and a call it does not have either throws or silently draws nothing.

## 2. Write the file

- One HTML file: a `<head>` with a `<title>`, a `<meta description>`, one
  `<meta property=... label=... type=...>` per property, a `<canvas>`, and inline
  `<script>` blocks.
- A property named `speed` is a global named `speed`. Read the globals inside the
  draw loop, never once at load, so a property change shows up at once.
- The draw loop must call `window.requestAnimationFrame(draw)` again at the end of every
  frame, or the effect stops after one frame.
- Every script runs with a deadline: two seconds for the top-level script, 100 ms for
  each frame's callbacks. A script that runs over is stopped. A `while (true) {}` never
  ends, so it is never in an effect.
- A script may hold 256 MB of memory. A script that allocates past it is stopped: at load
  the effect is refused, and in a frame the frame is dropped. Nothing in an effect may
  allocate without end.
- Use only the calls in the guide's supported list.

## 3. Check it

```
canvas-rgb effects check my-effect.html
```

The check needs no daemon. It parses the file, renders 120 frames and prints the name,
the properties, the frame times and whether the picture moves.

Fix the file and run the check again until it passes. By default, a check that exits non-zero
means a **problem**:

- the file does not parse: the message is the parser's own, and it names the problem
- the script threw (including while drawing the library picture): the error is named, with
  the line in the script
- the script ran over its deadline: the message says how long it had
- the script allocated past its 256 MB: the error says "out of memory" (or "string too
  long" for one string over 1 GB)
- the picture stays fully black on every frame
- the file is over 1048576 bytes: the message is `{file} is over 1048576 bytes, more than an
  effect file may hold`, the same cap an import has

A still picture, a single solid color, an ignored `<meta>` tag, and library-picture checks
are reported as plain **notes** and keep exit 0. A solid color or breathing effect passes.

`--png frame.png` writes frame 60 as a PNG, which is the quickest way to see what an
effect actually draws.

### Shipped effects must pass `--strict` too

```
canvas-rgb effects check my-effect.html --strict
```

With `--strict`, the command scores the effect's library tile (64x40, 24 frames) the way the
daemon does and checks it against the bar in the guide ("The library tile"): at least
60 % lit on average, every row and column lit, no jump of more than 10 % where the loop
restarts. Still pictures, one flat color, ignored `<meta>` tags, and tiles under the bar all
make `--strict` exit non-zero. The numbers are printed as `tile`, `tile seam` and `tile bar`.

```
canvas-rgb effects check my-effect.html --preview tile-preview
```

writes `tile-preview/my-effect.gif` and `tile-preview/my-effect-sheet.png` (all 24 frames in
a grid). **Look at the sheet** (open the PNG) before calling the tile good: the numbers say
how lit it is and not whether it is beautiful or whether the loop reads as a loop.

When the tile fails, fix it in the file with one `<meta thumbnail ...>` tag and run the
check again; do not change the effect to suit the tile:

- the effect builds up slowly (rain, ink): raise `warm_up`;
- the effect has a period: set `loop` to the period, or a whole number of periods;
- the effect has no period: set `crossfade` (up to 12 frames);
- the defaults make a poor tile: `props="key=value;key=value"` is the showcase look;
- the effect is dark on purpose: `dark_on_purpose="why"` (the reason is printed; it
  exempts the lit share only);
- the loop is meant to jump (a strobe): `loop_jump_on_purpose="why"` (exempts the seam only).

A `<meta thumbnail>` tag that does not parse is ignored with a warning: without `--strict`
it is a note, and with `--strict` it fails the check. Read the note and problem lines.

## 4. Install it

```
canvas-rgb effects import my-effect.html --run <run>
```

The daemon writes the file into `%APPDATA%\canvas-rgb\effects\`. A file of the same
name is only overwritten with `--replace`. The effect's id is `html:` plus the file's
name without the extension.

The `canvas-rgb-scene` skill gives you its run id; on your own, pick one as that skill's rule 1
says, for example `agent-20261115-1530`. The run records the import, so the run can delete the effect later and nothing else. With
`--run`, `--replace` overwrites only an effect that same run imported, and only while its source
is still what the run imported (the old file is copied into the run's folder first); it refuses
any other, one someone else has changed since, one whose source cannot be read, and a file
`effects list` does not show. Without `--run`, `--replace` is a plain
overwrite: no record and no copy. Never pass `--replace` while a scene is being built.

## 5. Look at it before calling it done

The check's `--png` and the tile sheet from step 3 are the proof: open them and say what you see.
How the effect looks on the lights is unchecked until the person looks. It is in the Effects view
of the app.

## Porting someone else's effect

- Keep the author's credit in a comment at the top of the file: their name, and where
  the effect came from.
- Never publish or share another person's effect. A ported effect is installed on the machine
  that uses it, and the file stays there.
- A ported effect may use calls the runtime does not have. Take them out, or replace
  them with something the guide lists, and say what you changed.

## Building a scene from effects

To put effects into a scene, or to tune effects into presets and a scene, use the
`canvas-rgb-scene` skill. It calls this skill when a new effect has to be written.
