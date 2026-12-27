---
title: Porting from SignalRGB
summary: Fix a SignalRGB effect that does not work in canvas-rgb.
order: 8
---

canvas-rgb is not affiliated with or endorsed by SignalRGB.

If you have a SignalRGB `.html` effect that does not run or looks wrong in canvas-rgb, run it
through the checker first, see which line failed, and apply the matching fix below.

## 1. Check the file before you import it

`canvas-rgb effects check` runs without the background service and prints errors and notes with
the exact line numbers from your file:

```sh
canvas-rgb effects check my-effect.html
```

Here is real output from checking a starter template:

```text
name        Particles
description Drifting glowing sparks over black.
properties
  primary      color    #ff9a2e
  secondary    color    #ff2d6f
  background   color    #000000
  count        number   18
  size         number   28
  speed        number   28
frames      120 rendered, 3.565 ms mean, 5.035 ms max
picture     changes over time, not one flat color
note        The picture in the library is dark: 25 % of it is lit.
note        Part of the picture in the library stays dark: 37 of 40 rows are lit.
note        Part of the picture in the library stays dark: 60 of 64 columns are lit.
note        The picture in the library jumps when it restarts: 13.6 % changes between the end and the start.
```

How to read what it prints:

- `problem` (exit code `1`): the file did not load, a script threw an error, hit a time limit, or
  stayed completely black on every frame.
- `note` (exit code `0`): things worth knowing, such as a static picture, one solid color, an
  ignored `<meta>` tag, or a dark library tile. A solid or slowly glowing effect still passes.
- `script` / `line N, col M`: the line and column in your HTML file where the error happened.
- `--json`: prints the same details as JSON, with `problems`, `notes`, `errors`, `warnings`, and
  `diagnostics` (each carrying `severity`, `message`, `line`, `column`, and `kind`).
- `--png frame.png`: saves frame 60 so you can look at what the effect draws.
- `--preview folder`: writes the 24-frame library tile as a GIF and a contact sheet PNG.
- `--strict`: applies the stricter bar used for effects shipped with canvas-rgb.

When an effect uses sound, `effects check` feeds it a made-up moving sound and prints:

```text
sound       checked with a made-up moving sound (no audio device opened)
```

## What already works now

Before editing a file, do not remove these — canvas-rgb supports them already:

- **Clipping**: `ctx.clip()` and `ctx.clip("evenodd")` (nested up to depth 32, 32 MB mask cap).
- **Shadows**: `ctx.shadowBlur` (0 to 64 px), `ctx.shadowColor`, `ctx.shadowOffsetX`, and
  `ctx.shadowOffsetY`.
- **Extra canvases**: `document.createElement("canvas")` (32 MB total across all offscreen
  canvases, up to 4096 px per edge).
- **Drawing one canvas onto another**: `ctx.drawImage(canvas, ...)` with 3, 5, or 9 arguments,
  including self-copies with overlap.
- **Line styles**: `ctx.lineCap`, `ctx.lineJoin`, `ctx.miterLimit`, `ctx.setLineDash`,
  `ctx.getLineDash`, and `ctx.lineDashOffset`.
- **Conic gradients**: `ctx.createConicGradient(startAngle, x, y)`.
- **Timers**: `setTimeout`, `clearTimeout`, `setInterval` (16 ms minimum, one catch-up firing per
  frame), and `clearInterval` (128 active timers total).
- **Sound**: `engine.audio.level` (`-100` to `0`), `engine.audio.density` (`0` to `1`), and
  `engine.audio.freq` (`Float32Array` of 200 whole numbers from `0` to `100`). Add
  `<meta needs="audio" />` if your script reads it through a variable alias or bracket access.
- **Load events and canvas lookup**: `addEventListener("DOMContentLoaded", fn)`,
  `addEventListener("load", fn)`, `window.onload`, `document.body.onload`, `<body onload="...">`,
  global `onReady()`, `window.innerWidth`, `window.innerHeight`,
  `document.getElementsByTagName("canvas")`, `document.querySelector`, and
  `document.querySelectorAll`.
- **Property type aliases**: `list` and `select` are read as `combobox`; `text` is read as
  `textfield`.

## What still does not work

If `effects check` reports one of these (or a feature silently does nothing), use the matching
fix below:

- **Text drawing**: `fillText` draws nothing (it only logs a debug note). `strokeText`,
  `measureText`, `font`, `textAlign`, and `textBaseline` are not available.
- **Paths**: `ctx.roundRect`, `ctx.arcTo`, and `ctx.isPointInPath`.
- **Images and patterns**: `ctx.createPattern`, and `ctx.drawImage` from an `<img>`, URL, or
  anything other than a canvas.
- **Filters and smoothing**: `ctx.filter` and `ctx.imageSmoothingEnabled`.
- **Other DOM elements and storage**: `document.createElement` for any tag other than `"canvas"`,
  and `localStorage`. Mouse, keyboard, and resize listeners are accepted but never fire.
- **Network calls**: `fetch`, `XMLHttpRequest`, `WebSocket`, and external `<script src="...">`.
- **ES modules**: `<script type="module">` runs as a normal script, so `import` and `export` fail.

## Common fixes (before and after)

### Rounded rectangle (`roundRect`)

Before:

```js
ctx.roundRect(10, 10, 100, 60, 8);
ctx.fill();
```

After:

```js
function roundedRect(x, y, w, h, r) {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r);
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}
roundedRect(10, 10, 100, 60, 8);
ctx.fill();
```

### Blur filter (`ctx.filter`)

Before:

```js
ctx.filter = "blur(8px)";
ctx.fillStyle = "#00c8ff";
ctx.fillRect(40, 40, 80, 40);
```

After:

```js
ctx.shadowColor = "#00c8ff";
ctx.shadowBlur = 12;
ctx.fillStyle = "#00c8ff";
ctx.fillRect(40, 40, 80, 40);
```

### Saved settings (`localStorage`)

Before:

```js
var savedSpeed = Number(localStorage.getItem("speed")) || 30;
```

After:

```html
<!-- Add a property in <head> so canvas-rgb saves it for you -->
<meta property="speed" label="Speed" type="number" min="0" max="100" default="30" />
```

```js
var savedSpeed = speed;
```

### Text labels (`fillText` / `strokeText` / `measureText`)

Before:

```js
ctx.font = "16px sans-serif";
ctx.fillStyle = "#ffffff";
ctx.fillText("LIVE", 20, 40);
```

After:

```js
// Remove text calls; lights only show color, not readable words.
```

### External images (`new Image()` / `drawImage` from URL)

Before:

```js
var img = new Image();
img.src = "https://example.com/texture.png";
ctx.drawImage(img, 0, 0, 320, 200);
```

After:

```js
// Draw the texture onto a canvas with gradients or shapes instead.
var g = ctx.createLinearGradient(0, 0, 320, 200);
g.addColorStop(0, "#00c8ff");
g.addColorStop(1, "#ff2e7a");
ctx.fillStyle = g;
ctx.fillRect(0, 0, 320, 200);
```

### External script or module (`<script src>` / `import`)

Before:

```html
<script type="module">
  import { blend } from "./helpers.js";
</script>
```

After:

```html
<script>
  // Paste the helper function directly inside the inline script.
  function blend(a, b, t) { return a + (b - a) * t; }
</script>
```

### Properties read once at load

Before:

```js
var myColor = tint;
function draw() {
  ctx.fillStyle = myColor;
  ctx.fillRect(0, 0, 320, 200);
  window.requestAnimationFrame(draw);
}
```

After:

```js
function draw() {
  // Read globals inside draw() so slider and color changes apply right away.
  ctx.fillStyle = tint;
  ctx.fillRect(0, 0, 320, 200);
  window.requestAnimationFrame(draw);
}
```

## Before you share an effect

- Check any effect you did not write with `canvas-rgb effects check <file>` before sharing or
  passing it on.
- Ask its author before you share or republish their effect, and keep their credit and license
  comment at the top of the file.
