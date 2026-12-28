---
name: canvas-rgb-port-signalrgb
description: Port a SignalRGB HTML effect to canvas-rgb for the person's own use. Use when asked to adapt, convert, or fix a third-party SignalRGB effect file so it runs in canvas-rgb.
---

# Porting a SignalRGB effect to canvas-rgb

Use this skill when the person gives you a SignalRGB-format `.html` effect and asks to make it
work in canvas-rgb on their PC.

The command is `canvas-rgb`. If the terminal does not find it, run `canvas-rgb-cli.exe` in the
install folder: it sits two folders above this file.

## Legal rule

Someone else's effect stays on this person's PC.

- Keep the original author's name, source link, and license comment at the top of the file.
- Never commit, publish, upload, or share the ported effect anywhere.
- Install it only on the machine that uses it, and leave the file there.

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

## 1. Read the effect reference

Open https://iamchumby.github.io/canvas-rgb/docs/effects.md for the file format, property types,
and the current list of supported and missing JavaScript and Canvas 2D calls. If you cannot reach
that page, say so and let `effects check` in step 3 report what fails on this installed version.

## 2. Work on a copy

Copy the person's file before editing it so the original stays untouched. Leave the author and
license comment block intact at the top of the copy.

## 3. Check the file

```
canvas-rgb effects check my-effect.html --json
```

`effects check` runs without the background service. It parses the file, renders 120 frames on a
320x200 canvas, checks movement and color, scores the library tile, and prints errors with the line
and column where the script failed.

Run `canvas-rgb effects check --help` to see all options supported by this version. Some newer
versions include a strict flag for the library-picture bar; use it only when help lists it.

Useful options:

- `--png frame.png`: saves frame 60 so you can open and inspect what it draws.
- `--preview tile-preview`: saves the 24-frame library tile GIF and contact sheet PNG.
- `--prop key=value`: draws the 120 frames and PNG with custom property values.

## 4. Fix what fails

Change only what is needed to make the effect run in canvas-rgb, and keep a list of every change
you make. Ask the person first if a fix changes how the effect looks or behaves in a big way.

Common issues to check against https://iamchumby.github.io/canvas-rgb/docs/effects.md (read the full list there):

- **External scripts, modules, or network calls**: inline helper code from `<script src>` or
  `<script type="module">` (`import` and `export` fail). Remove `fetch`, `XMLHttpRequest`, and
  `WebSocket`.
- **Saved browser state**: replace `localStorage` with `<meta property=... label=... type=...>`
  tags in `<head>` so canvas-rgb saves the settings for the person.
- **Property reads**: read property globals inside the draw loop rather than once at load, so
  changes take effect right away.
- **Animation loop**: call `window.requestAnimationFrame(draw)` at the end of every frame so the
  effect keeps drawing.
- **Text drawing**: `fillText` draws nothing, and `strokeText`, `measureText`, `font`,
  `textAlign`, and `textBaseline` are missing. Remove text labels.
- **Paths, images, and filters**: replace `ctx.roundRect` with `quadraticCurveTo`, remove
  `ctx.createPattern` and external `<img>` loads, and replace `ctx.filter` blurs with supported
  drawing calls.
- **Newer Canvas 2D and audio APIs**: features such as `ctx.clip`, offscreen canvases,
  `ctx.drawImage` from a canvas, shadows, `setInterval`/`clearInterval`/`clearTimeout`, and
  `engine.audio` depend on the installed canvas-rgb version. Keep them if `effects check` passes;
  replace or remove them only if the check reports them missing.

## 5. Re-check and look at the picture

Run `canvas-rgb effects check my-effect.html --png frame.png --preview tile-preview` again until
it exits `0`. Open `frame.png` and `tile-preview/my-effect-sheet.png` and describe what you see.
If the effect only fails the library tile score, tune the `<meta thumbnail ...>` tag instead of
changing the artwork.

## 6. Import under a run id

Pick one run id (for example `agent-20261115-1530`, using `A-Z`, `a-z`, `0-9`, `.`, `_`, or `-`).
Import the finished file:

```
canvas-rgb effects import my-effect.html --run <run>
```

The import fails without writing if the background service is down. Never pass `--replace` on an
effect you did not import in this run.

Do **not** switch the person's lights to the new effect unless they ask you to in this
conversation. Tell them:

- where the imported effect is (`html:<file-stem>` in the Effects view),
- what changes you made to port it,
- that the original author and license comment were kept,
- that the ported file stays on this PC and was not uploaded or shared,
- and that how it looks on their real lights still needs their own eyes.
