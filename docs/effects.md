# Writing a canvas-rgb effect

An effect is one HTML file. canvas-rgb reads the file's head for the effect's name and
its properties, runs the scripts in an embedded JavaScript engine, and draws with a
Canvas 2D context. No browser is involved.

The same file format works for effects you write yourself and for SignalRGB effects you
download. A SignalRGB effect that only uses the supported calls runs as it is.

## The file

An effect file is a small HTML document:

```html
<head>
  <title>The name in the library</title>
  <meta description="One line about what the effect does." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="12" />
</head>
<body>
  <canvas id="stage" width="320" height="200"></canvas>
</body>
<script>
  // The effect's code.
</script>
```

The runtime is a scanner, not a browser. It looks for these tags and treats everything
else as text:

- `<title>` — the name in the library. Without one, the effect's id is used, which for a
  user effect is `html:` and the file's stem.
- `<meta description="...">` — one line under the name.
- `<meta property="..." label="..." type="..." ...>` — one per property. See below.
- `<canvas id="..." width="..." height="...">` — the surface to draw on.
- `<script>` — the program. Inline scripts only. A `<script src="...">` has no body and
  is skipped.

Comments, doctypes and CDATA are skipped. Several `<script>` blocks run in order.

## The properties

Each property is one `<meta>` tag with a `property` (the key), a `label` (the name in
the editor) and a `type`.

| Type | What it is | Example |
| --- | --- | --- |
| `color` | A color. The default is a hex string. | `<meta property="tint" label="Tint" type="color" default="#19e6ff" />` |
| `number` | A number with a range. `min`, `max` and `step` are optional; they default to 0, 100 and 1. A step of zero or below is replaced by 1 with a warning. | `<meta property="speed" label="Speed" type="number" min="0" max="100" default="12" />` |
| `boolean` | A switch. The default is `true` or `1`. | `<meta property="glow" label="Glow" type="boolean" default="true" />` |
| `combobox` | A list of choices. `values` holds the options, separated by commas. The default must be one of them; if it is not, the first one wins. | `<meta property="shape" label="Shape" type="combobox" values="circle,square" default="circle" />` |
| `hue` | A hue in degrees. The editor shows 0 to 360. The default must be a finite number. | `<meta property="hue" label="Hue" type="hue" default="180" />` |
| `textfield` | A free-form string. | `<meta property="label" label="Label" type="textfield" default="hello" />` |

`list` and `select` are read as `combobox`. `text` is read as `textfield`. A type the
runtime does not know is read as a text field.

A color default may be `#rgb` or `#rrggbb`. A number default that is not a number falls
back to `min`. Every numeric attribute of a property tag — a number's `min`, `max`, `step`
and default, and a hue's default — must be a finite number: `NaN`, `inf`, `-inf`,
`Infinity` and a value that overflows to infinity are reported, and the property is ignored
with a warning like any other property the file describes badly. A number's `step` of zero
or below is reported too, but the property is kept: the step becomes the default (`1`), and
the warning names the property and the step. The editor divides by the step, so zero would
give no value, and a negative step moves the slider backwards. A number property whose
`min` is above its `max` is ignored the same way. The effect loads and runs, and the editor
shows one property less when a property is ignored.

## The library tile

The Effects library shows each effect as a 64x40 tile that loops 24 frames. The daemon
renders it with no device involved: 1 second of warm-up, then 2 seconds at the schema
defaults. An effect that builds up slowly, has a period of its own, or looks poor at its
defaults says how its tile is rendered with one optional tag:

```html
<meta thumbnail warm_up="1" loop="4.5" crossfade="0" props="speed=100;ink1=#ff0000" />
```

| Attribute | What it is |
| --- | --- |
| `warm_up` | Seconds the effect runs before the first tile frame. Default 1, at most 30. |
| `loop` | Seconds the 24 frames cover. Set it to the effect's period (or a whole number of periods) so the loop closes. Default 2, from 0.5 to 30. |
| `crossfade` | Frames at the end of the loop that fade into its start, for an effect with no period. Default 0, at most 12. |
| `props` | `key=value` pairs separated by `;`, laid over the defaults for the tile only: the showcase look. A key must be one of the file's properties and a value valid for its type. |
| `dark_on_purpose` | The reason a mostly dark tile is right. It exempts the tile from the lit-share bar below, and from nothing else. |
| `loop_jump_on_purpose` | The reason the loop is meant to jump where it restarts (a strobe). It exempts the tile from the seam bar below, and from nothing else. |

A tag that does not parse (`loop="4.5s"`, a `props` key the file does not have, a value
that is not valid for its property, `yes` for a boolean) is ignored with a warning: the
effect loads and runs with the default tile, and `effects check --strict` lists the warning as a
problem (without `--strict`, it is a note). The tile never changes how the effect runs on the lights.

A property tag the file describes badly (a color with no default, a combobox with no
values) is ignored the same way: the effect loads and runs, the editor shows one property
less, and the warning says which one.

A render is stopped after 30 seconds (`RENDER_BUDGET`) and the library shows no tile for that
effect for a while (it is asked for again after 10 minutes, since running out of time says how
busy the machine was and not what the effect is); at most two tiles render at once. A tile frame
is never dropped for being slow: the lights drop a frame that runs past 100 ms and keep the last
good one, but that depends on how busy the machine is, and a tile has to be the same picture on
every machine. A tile frame runs to its end, held only to the time the render has left (a script
that never returns is stopped there, and the tile is retried later). A frame that fails any other
way fails the tile render for good, so a tile is never a quietly different picture. Whether a
render finishes in time depends on the load; the picture does not. The library plays every tile at 12.5 frames a second,
so 24 frames take 1.92 seconds. `loop` is simulated time: a 16 s loop plays about 8.3 times faster
than the effect runs.

A tile is rendered with a fixed seed, so the same effect always draws the same tile: an
effect that draws from the clock (Fire, Rain) would draw a different picture every time the
library opened.

A render that fails (the effect does not build, its script throws, it panics) is remembered
until the effect file changes, and the answer says the tile was given up (the library shows no
tile for that effect). A render that only ran out of its budget says how busy the PC was, not
what the effect is, so it is remembered for 10 minutes (`TIMEOUT_RETRY_AFTER`) and then tried
again. The library does not ask for either on every open.

The quality bar a tile has to pass, measured on the 24 frames (a pixel is lit when its
lightness, the CIE L\* of its color, is at least 12 of 100: a near-black or dim gray is
not lit and a vivid blue or violet is):

- at least 60 % of the pixels lit on average (unless `dark_on_purpose` is set);
- every row and every column lit at some point over the loop: a pixel counts for its row and
  column when any frame lights it, and at least 25 % of the row's or the column's pixels must be
  lit;
- the loop seam, the last frame against the first, differs by at most 10 % (mean absolute
  difference over all channels), unless `loop_jump_on_purpose` is set;
- the largest step between consecutive frames is at most 10 % mean absolute difference. The last
  frame is compared with the first only by the seam bar;
- at the top or the bottom of a frame, at most 3 rows may be completely unlit: a band of
  black across a tile is a broken tile. The rows are counted per frame, so a band that only
  some other frame of the loop lit still fails.

`effects check --strict` prints the tile's scores and fails a tile under the bar. Without
`--strict`, `effects check` reports library-picture findings as plain notes and keeps exit 0.
The thresholds are the tile quality constants the daemon uses.

## The globals rule

A property named `speed` is a global named `speed`. The value is installed as a global
before the script runs, and again after the script's top-level code has run.

That second pass matters. SignalRGB effects declare their properties with `var`, so the
declaration would otherwise overwrite the value. After the declaration the runtime puts
the value back.

The types follow SignalRGB's convention:

| Property type | The global is |
| --- | --- |
| `color` | a string, `"#rrggbb"` |
| `number` | a number |
| `boolean` | a boolean |
| `combobox` | a string, the chosen option |
| `hue` | a number, degrees |
| `textfield` | a string |

Read the globals inside the draw loop, not once at load. A property the user changes
takes effect on the next frame only if the loop reads it every frame.

## The canvas

```html
<canvas id="stage" width="320" height="200"></canvas>
```

- The size is in pixels. 320x200 is the default, and it is the logical size the daemon
  renders at. An edge may not be over 4096.
- The id defaults to `canvas` when the file does not give one. The script finds the
  canvas with `document.getElementById(id)`.
- The picture is drawn in the canvas' own coordinates. The daemon scales it to the
  device.

## The draw loop

The effect asks for frames with `requestAnimationFrame`:

```js
function draw(timestamp) {
  // Draw here.
  window.requestAnimationFrame(draw);
}
window.requestAnimationFrame(draw);
```

- The callback is called once per frame and receives the frame's timestamp in
  milliseconds.
- The effect runs at 60 frames a second, whatever the daemon's frame rate is. The
  runtime turns the daemon's variable step into whole 60 Hz frames.
- The callback must register itself again, or the effect stops after one frame.
- `performance.now()` and `Date.now()` return the effect's own clock, in milliseconds.
  They do not follow the wall clock.

## The deadline

Every script runs with a deadline.

- The top-level script, the one that runs when the effect is loaded, has two seconds.
- Each frame's callbacks have 100 ms. That is one whole frame at the daemon's slowest
  rate (10 frames a second); at 60 frames a second it is six frames.

A script that runs over its deadline is stopped where it stands. The frame is dropped,
the last good picture stays on the lights, and the effect is reported as timed out.
The stopped `requestAnimationFrame` or `setTimeout` callback is then run again on a
later frame, up to ten times in a row, so one busy moment on the PC (a game loading,
for example) does not freeze a playing effect for good. Any frame that finishes
without running over its deadline resets that count. After ten retries in a row the
callback is dropped for good and the render loop keeps running on the last good
picture. An effect whose top-level script runs over is refused: it never loads at all.

This is what stops `while (true) {}` from freezing the lights.

An effect that runs over 100 ms frame after frame is stopped: its script is not called again, its
last picture stays, and it shows as failed with the reason. What counts is the processor time the
effect used in those frames, six seconds of it in all, and each frame that finishes in time takes a
little off again. A busy or sleeping PC does not count against an effect.

A script is asked to stop only between its own steps, and one long built-in call can run far past
its deadline. So each effect runs on a thread of its own. An effect that does not answer is turned
off once it has used a few seconds of processor time past the deadline, or, when it gets none,
after about half a minute. It then shows as failed, its lights keep the last picture, and
everything else goes on. A file of yours that was turned off while it was loading is not loaded
again, at the next start either, until you change the file or import it again; a shipped effect is
tried again when you restart the app. While two files that were turned off are still running in the
background, no other effect of yours starts; the shipped effects do. Restarting the app clears them.

## Memory

An effect's script may hold 256 MB. The cap leaves room for the largest canvas (4096 ×
4096 reads back as a 64 MB buffer) plus the effect's own data. A script that allocates
past the limit is stopped:

- at load, the effect is refused with a script error that says "out of memory";
- in a frame, the frame stops where it is, what the canvas already holds stays on the
  lights, and when frames keep failing the effect is reported as failed.

A script error in a frame is logged and the last good frame stays on the lights. One failed
frame, or a frame dropped for running past its deadline, does not mark the effect failed.
When frames keep failing in a row for about a second, the effect is reported as failed with
the script's error: its group still draws and its effect is still called, so the last frame
stays on the lights and in the live preview, while the scenes and status answers name the
effect and why and the editor shows Failed with the reason instead of Running. A group is
dark only when its effect could not be built or panicked. As soon as a frame finishes again,
the effect is running again. A script that an error ended for good, with no frame or timer left to
run, is reported as failed after the same second.

A single string has its own cap of 1 GB: a script that builds a longer one is stopped
with "string too long" before the memory limit is reached.

What canvas-rgb keeps for an effect outside the script's own memory (its canvases, their paths
and saved states, and gradient colors) has one total of 64 MB per effect. Past it the call throws
a `RangeError` that says the effect holds too much. A canvas the script has dropped does not
count: it is collected when the room is needed.

Some single paints cannot be stopped once they start, so they are held to a size. A conic
gradient paints at most 1,100,000 pixels at once, which covers the largest canvas the lights are
drawn from (1280 × 800). A linear or radial gradient of more than 16 color stops is held to
400 million pixels times stops. A stroke is cut into at most 20,000 dashes. Past any of these the
call throws a `RangeError` that names the limit.

This is what stops `const a = []; for (;;) a.push(new Array(1e5).fill(1));` from
growing the daemon until Windows ends it.

## What the runtime supports

This list comes from the runtime's own source.

### JavaScript

The engine is QuickJS, so ordinary JavaScript works: arrays, objects, closures, `var`,
`let`, `const`, functions, `Math`, `JSON`, `String`, `Array`, `Object`, `Number`,
`Date`, `RegExp`, `Promise` and the usual operators.

The host adds these:

| Name | What it is |
| --- | --- |
| `window` | The global object. |
| `window.innerWidth`, `window.innerHeight` | The effect canvas' logical width and height. |
| `engine.audio` | PC sound levels while playing: `level` (`-100` to `0` dB), `density` (`0` to `1`), and `freq` (a `Float32Array` of 200 whole numbers from `0` to `100`). See [Audio](#audio). |
| `document.getElementById(id)` | The canvas element, or an empty object for another id. |
| `document.getElementsByTagName(tag)` | An array holding the canvas element for `"canvas"`, or an empty array for any other tag. |
| `document.querySelector(sel)`, `document.querySelectorAll(sel)` | Finds the canvas element for `"canvas"`, `"#<id>"`, or `"canvas#<id>"` (same object as `getElementById`). Any other selector returns `null` or `[]`. |
| `document.createElement("canvas")` | Creates an offscreen canvas (default 300x150). Total offscreen pixels are capped at 32 MB per effect, and each edge at 4096. Any other tag throws an error. |
| `document.body`, `document.documentElement` | Minimal objects with read-only `clientWidth`, `clientHeight`, `offsetWidth` and `offsetHeight` matching the canvas size, plus an ignored `style` object. `document.body.appendChild(node)` does nothing and returns `node`. `document.body.onload` aliases `window.onload`. |
| `addEventListener(type, fn)`, `removeEventListener(type, fn)` | Available on `window`, `document` and every canvas. `"DOMContentLoaded"` and `"load"` run once after the scripts finish (up to 64 listeners total), followed by `window.onload` (including `<body onload="...">` and `document.body.onload`), then a global `onReady()` when the page did not already call or register it. Assigning `window.onload` after load does not run it. Every other event (mouse, keyboard, resize and so on) is accepted and never fires. |
| `canvas.getContext("2d")` | The 2D context. Any other kind of context gives `null`. |
| `canvas.id`, `canvas.width`, `canvas.height`, `canvas.style` | The canvas' own values (`style` is an ignored object). Setting `width` or `height` clears the canvas and resets its 2D context state; edges past 4096 throw a `RangeError`. |
| `requestAnimationFrame(fn)` | Queues the callback and returns an id. Several callbacks may be queued, up to 64; they run in order on the next frame. A function that is already waiting for the next frame is not queued a second time. |
| `cancelAnimationFrame(id)` | Stops the callback with that id, if it has not run yet. |
| `setTimeout(fn, delay)` | Queues a one-shot callback on the effect clock and returns a numeric id. A missing, negative or NaN delay counts as zero. Shares a 128-timer cap with `setInterval`. |
| `clearTimeout(id)` | Cancels a pending timeout or interval with that id. |
| `setInterval(fn, delay)` | Repeats a callback on the effect clock (minimum 16 ms, at most one catch-up firing per frame) and returns a numeric id. Shares a 128-timer cap with `setTimeout`; exceeding it throws a `RangeError`. |
| `clearInterval(id)` | Stops an active interval or timeout with that id. |
| `Math.random()` | A seeded generator. A run is reproducible. |
| `performance.now()` | The effect's clock in milliseconds. |
| `Date.now()` | The effect's clock in milliseconds. |
| `console.log/info/warn/error` | Written to the daemon's log. |

Scripts run in sloppy mode, like a browser page, so an undeclared `i` in a `for` loop
is fine.

### Audio

This effect listens to your PC's audio level and frequency bars while it plays. No sound
is recorded or sent anywhere. If no audio device is connected, it sees silence.

| Property | Range | Silence | Meaning |
| --- | --- | --- | --- |
| `engine.audio.level` | `-100` to `0` | `-100` | Overall level in dB. |
| `engine.audio.density` | `0` to `1` | `0` | Spectral spread: near `0` for a pure tone, near `1` for broadband noise. |
| `engine.audio.freq` | 200 whole numbers, `0` to `100` | 200 zeros | `Float32Array` of 200 frequency bins (fits `new Int8Array(engine.audio.freq)`). |

`engine.audio.width` is not implemented (it is not part of SignalRGB's public LightScript
audio reference). `NaN` and infinite values never reach a script.

What turns audio capture on:

- `<meta needs="audio" />` in the `<head>` (or comma-separated in `needs`, such as
  `<meta needs="screen, audio" />`).
- Executable script code referencing `engine.audio`, `engine?.audio`,
  `window.engine.audio`, or `globalThis.engine.audio` (including inside template
  literal `${...}` expressions).

What does **not** turn audio capture on (the effect receives silence instead unless
`<meta needs="audio" />` is added):

- Mentions in HTML comments, `//` or `/* */` comments, quoted strings, template
  literal text, or regex literals.
- Bracket access (`engine["audio"]`, `engine['audio']`), destructuring
  (`const { audio } = engine`), or aliases (`const e = engine; e.audio`).

Audio capture starts only while at least one playing effect needs audio and stops as soon
as the last such effect stops. Each effect gets its own `engine.audio` object and array;
changing or replacing `engine`, `engine.audio`, or `engine.audio.freq` affects only that
effect.

### The Canvas 2D context

Properties:

| Name | Type |
| --- | --- |
| `fillStyle` | A color string or a gradient. |
| `strokeStyle` | A color string or a gradient. |
| `globalAlpha` | A number, 0 to 1. |
| `lineWidth` | A number. |
| `lineCap` | `"butt"` (the default), `"round"`, `"square"`. |
| `lineJoin` | `"miter"` (the default), `"round"`, `"bevel"`. |
| `miterLimit` | A finite positive number (default 10). |
| `lineDashOffset` | A finite number (default 0). |
| `shadowBlur` | A finite non-negative number, clamped to 64 px (default 0). |
| `shadowColor` | A CSS color string (default `"rgba(0, 0, 0, 0)"`). |
| `shadowOffsetX`, `shadowOffsetY` | Finite numbers in logical pixels (default 0). |
| `globalCompositeOperation` | `source-over` (the default), `lighter`, `copy`, `source`, `destination`, `destination-over`, `source-in`, `destination-in`, `source-out`, `destination-out`, `source-atop`, `destination-atop`, `xor`. |

Methods:

| Name | What it does |
| --- | --- |
| `clearRect(x, y, w, h)` | Clears the rectangle to transparent. |
| `fillRect(x, y, w, h)` | Fills the rectangle. |
| `strokeRect(x, y, w, h)` | Strokes the rectangle. |
| `beginPath()` | Starts a new path. Call it before each shape: one path holds 200,000 segments, and more are left out. |
| `closePath()` | Closes the path. |
| `moveTo(x, y)` | Moves the pen. |
| `lineTo(x, y)` | Draws a line to the point. |
| `quadraticCurveTo(cx, cy, x, y)` | A quadratic curve. |
| `bezierCurveTo(c1x, c1y, c2x, c2y, x, y)` | A cubic curve. |
| `arc(x, y, r, start, end, ccw)` | A circular arc. |
| `ellipse(x, y, rx, ry, rot, start, end, ccw)` | An elliptical arc. |
| `rect(x, y, w, h)` | Adds a rectangle to the path. |
| `fill()` | Fills the path. |
| `stroke()` | Strokes the path. |
| `clip([fillRule])` | Clips drawing to the current path (`"nonzero"` or `"evenodd"`). Intersects with any active clip. Capped at depth 32 and 32 MB of masks per effect. |
| `setLineDash(segments)` | Sets the dash pattern (up to 1024 entries). Negative or non-finite values leave the previous pattern in force. Odd lists are doubled. |
| `getLineDash()` | Returns a copy of the current dash pattern. |
| `save()` | Pushes the drawing state (including line styles and clip). The newest 256 are kept. |
| `restore()` | Pops the drawing state. |
| `translate(x, y)` | Moves the origin. |
| `scale(x, y)` | Scales the transform. |
| `rotate(radians)` | Rotates the transform. |
| `setTransform(a, b, c, d, e, f)` | Sets the transform. |
| `resetTransform()` | Clears the transform. |
| `createLinearGradient(x0, y0, x1, y1)` | A linear gradient. Call `addColorStop(offset, color)` on it, then use it as a style. It holds up to 16,384 stops. |
| `createRadialGradient(x0, y0, r0, x1, y1, r1)` | A radial gradient. |
| `createConicGradient(startAngle, x, y)` | A conic gradient starting at `startAngle` radians (`0` points right, clockwise) around `(x, y)`. Shares the gradient stop limit. |
| `drawImage(canvas, ...)` | Draws a canvas (3, 5 or 9 arguments), honoring transforms, alpha, compositing and clipping. Non-canvas sources throw a `TypeError`; no network fetch is made. Self-copy with overlap is safe. |
| `createImageData(w, h)` | A blank image with a `Uint8ClampedArray` of `w * h * 4` bytes. |
| `getImageData(x, y, w, h)` | Reads the pixels back. An area over 16.7 million pixels (4096 x 4096) throws a `RangeError`, as does `createImageData`. |
| `putImageData(image, x, y)` | Writes pixels. |
| `fillText(text, x, y)` | Does nothing. It logs that text is not supported. |

A shape that reaches more than a million pixels from the canvas is not drawn. A `fillRect` or `clearRect` that is
not rotated is cut to size and still drawn. A single `fill` or `stroke` with so many segments that it would take
seconds is left out.

### Colors

A color may be:

- `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`
- `rgb(r, g, b)`, `rgba(r, g, b, a)`
- `hsl(h, s%, l%)`, `hsla(h, s%, l%, a)`
- a name: black, silver, gray, `grey`, white, maroon, red, purple, fuchsia, magenta,
  green, lime, olive, yellow, navy, blue, teal, aqua, cyan, orange, pink, brown, gold,
  indigo, violet, darkblue, deeppink, hotpink, crimson, coral, darkgreen, darkred,
  khaki, lavender, salmon, tan, turquoise, beige, ivory, azure.
- `transparent`: fully see-through black.

A color text of more than 256 characters is one the runtime cannot read.

A color the runtime cannot read keeps the previous color, as in a browser, and so does
an assignment to `globalAlpha` outside 0 to 1 or to `lineWidth` that is not above zero:
the value already in force stays. Gradient stops may be added in any order; they are
painted in offset order.

### What is not supported

These are the calls a browser has and this runtime does not. A call that is not there is
`undefined`, so calling it throws "not a function"; the runtime reports the error and
keeps the last good frame. The one exception is `fillText`: it is there, it draws
nothing, and it writes a line to the log.

- Text: `strokeText`, `measureText`, and the text state `font`, `textAlign`,
  `textBaseline`. `fillText` draws nothing.
- Paths: `isPointInPath`, `arcTo`, `roundRect`.
- Images: `createPattern`, and `drawImage` from non-canvas sources (such as images or URLs).
- Filters: `filter`.
- Smoothing: `imageSmoothingEnabled`.
- The DOM: there is no `document.createElement` for tags other than `"canvas"`, no
  `localStorage`. Mouse, keyboard, resize and other non-load events passed to
  `addEventListener` are accepted and never fire.
- The network: no `fetch`, no `XMLHttpRequest`, no `WebSocket`.
- Modules: a `<script type="module">` is run as an ordinary script, so `import` and
  `export` do not work.

For before-and-after fixes when adapting a SignalRGB effect, see
`site/content/guides/porting-from-signalrgb.md`.

## Check the effect

In the commands below, `canvas-rgb` is the command-line tool: `canvas-rgb-cli.exe` in the folder
canvas-rgb is installed in.

```
canvas-rgb effects check sample-effect.html
```

The check needs no daemon. It parses the file with the same runtime the daemon uses and
renders 120 frames on the 320x200 canvas. It prints the name, the properties, the frame
times, and whether the picture moves and whether it is more than one flat color. The check
reads the file at the import's 1 MiB cap, so a file it refuses is one an import would refuse
too.

A script error and an ignored part of the file are reported with the line and column in the
file, the ones an editor shows. With `--json`, `diagnostics` holds each with `severity`,
`message`, `line`, `column`, `lines`, `more_lines` and `kind`. `lines` lists up to 50 lines of a
grouped finding and `more_lines` counts the others; `line` is the first. An error the script gives no position for (a thrown
string, a frame that ran too long) has no line.

In a checkout, `tools/check-signalrgb-batch.ps1 -Dir <folder> -Cli <canvas-rgb>` checks a folder
of effects and counts which missing features come up most. It prints counts only. Keep the folder
outside git (under `.build/`): someone else's effect never goes into the repository.

It also renders the effect's library tile (see [The library tile](#the-library-tile)). When an
effect needs audio, `effects check` feeds it the same made-up moving sound used for library
pictures (no audio device is opened).

By default, `effects check` separates findings into two kinds:

- **`problem`** (exit 1, `"the effect is likely broken"`): a script error (including during
  the library tile render), a time limit, a file that does not load, or a picture that stays
  fully black on every frame.
- **`note`** (exit 0): a picture that never moves, a picture of one solid color, ignored
  `<meta>` tags, grouped static import findings for unsupported calls (one entry per kind,
  with up to 50 lines per kind; a call the script guards, a name of its own, or a canvas call on a variable that was not
  given `getContext` is not listed), a warning when more than a quarter of the picture flashes
  strongly more than 3 times in a second (`This effect flashes quickly.`), and library-picture
  notes written in plain words (dark, jumps on restart, sudden change, dark rows). A solid
  color or breathing effect passes with exit 0.

With `--json`, `problems` and `notes` are separate arrays alongside the existing fields, and
`black` reports whether every rendered frame stayed fully black.

Pass `--strict` to apply the full standard used for effects shipped in this repository:
it prints the tile scores and exits non-zero when a load warning is reported, when every frame
is the same or the picture is one flat color, or when the library tile is under the bar. The
notes of the default check are shown too.

```
canvas-rgb effects check sample-effect.html --png frame.png
```

writes frame 60 as a PNG.

```
canvas-rgb effects check sample-effect.html --preview tile-preview
```

writes the tile into the folder as `sample-effect.gif` (the loop at the library's 12.5 frames a
second) and `sample-effect-sheet.png` (all 24 frames in a grid), so the picture can be looked
at, not only measured.

In a checkout of this repository, the binary has to be built first:

```
cargo run -p canvas-daemon --bin canvas-rgb-cli -- effects check sample-effect.html
```

## Install the effect

Two ways.

Copy the file into the effects folder:

```
%APPDATA%\canvas-rgb\effects\sample-effect.html
```

The daemon picks it up within five seconds. The effect's id is `html:` plus the file's
name without the extension, so `sample-effect.html` becomes `html:sample-effect`.

A file copied in by hand is read with a cap: an effect file over 8 MiB is never read. The
library lists it under the files that did not load, with its size and the limit, so you can
see which file it is; it never plays, and it can still be deleted. The import limit below is
smaller (1 MiB): a file that came through `effects import` is always under 1 MiB, while a
file copied into the folder or edited there may be larger, up to the 8 MiB read cap.

Or let the daemon write the file:

```
canvas-rgb effects import sample-effect.html
```

The import checks the file name, parses the file before it writes anything, and writes
it atomically. A file of the same name is only overwritten with `--replace`:

```
canvas-rgb effects import sample-effect.html --replace
```

A file name may hold English letters (A-Z, a-z), digits (0-9), spaces, `-`, `_` and `.`, and it must end in
`.html`. A name you import or create may be at most 219 characters: the file system
allows 255 units in one name, and an import writes through a temporary name longer than
the file's, so a longer new name is refused before anything is written. A file already in
the folder with a longer name still lists, plays, opens and deletes. No folders, no `..`,
no name Windows reserves, and no name that would carry a built-in effect's id
(`solid.html` is refused).

To take an effect out again, press **Delete effect** on it on the Effects page, or call the API. The API
needs the token, like every other route:

```
DELETE /api/v1/effects/html:sample-effect
```

A stack that uses the effect, as a layer or as a mask, stays. The question before the delete in
the app names those stacks. A stack that is playing is drawn again without the layer (a layer
whose mask is gone is drawn unmasked), and its other layers run on without restarting. The same
holds the other way: **Undo**, or an import over the file, reaches a playing stack at once. A
scene that plays the effect is different: the delete is refused first with a `409` naming the
scenes, and **Delete anyway** (or `?force=true` on the API) removes it and those groups go dark.
The command line's `effects delete --run` refuses an effect a scene plays unless `--force` is
given, and always refuses one a saved stack uses as a layer or as a mask.

## Edit an effect's code in the app

**New effect** on the Effects page has an **HTML effect** entry. *Copy* starts from
any HTML effect in the library, a user one or a stock one the daemon ships, and keeps that file's
author and license comment at the top. *Blank* starts from the smallest file that runs: the
structure above, two properties and a draw loop that moves. A Rust built-in has no HTML file, so
it is not offered as a copy.

The editor shows the daemon's preview of the draft beside the code: a few frames rendered a
moment after typing stops, with the runtime's errors marked on the line they came from, and the
check's warnings under the code. The property controls come from the file's own
`<meta property>` tags, so the draft is tried with the same controls the effect gets in the
library. **Show code** hides the code pane when the preview and the controls are what you need.

**Try on the lights** runs the draft on the devices without writing anything. It keeps running
while the editor is open, stops when you press Stop or leave the editor, and the effect that ran
before comes back. A preset key inside the editor sets the draft's values; it never starts the
saved effect.

**Save** writes the file into the effects folder, keeps its values, and the library shows it. A
group of the active scene that already plays the effect is reloaded with the new file and values;
the other groups are left playing what they had. Save never starts the effect on a group that does
not already play it: **Play on …** on the Effects page is the separate press that starts it there.
**Save without playing** writes the file and values without reloading the groups that play it.
A new effect has one **Name**: the field shows the code's `<title>`, typing in the field rewrites that
one line, and the file name shown under it is worked out from the name (with a free-numbered
variant when the plain one is already in the library). A file of
the same name is replaced only after the editor asks. **Edit code**, beside Delete on any
`html:` effect, opens that file in the same editor.

**Export**, beside Edit code, saves the effect's file as it was last saved. Code an editor kept
and you never saved is left out, and the message says so. Starting values and presets set in the
library stay in canvas-rgb; only **Save** in the editor writes values into the file. `effects source <id> --out <file>`
does the same from the command line.

## A complete example

This effect is a bright head that crosses the canvas and leaves a fading trail behind
it. It is the whole file.

```html
<head>
  <title>Comet</title>
  <meta description="A bright head with a fading trail, crossing the canvas." />
  <meta property="background" label="Background" type="color" default="#1c2270" />
  <meta property="head" label="Head" type="color" default="#ffe9a8" />
  <meta property="trail" label="Trail" type="color" default="#ff7a3c" />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="30" />
  <meta property="glow" label="Glow" type="boolean" default="true" />
</head>

<body style="margin: 0; padding: 0">
  <canvas id="stage" width="320" height="200"></canvas>
</body>

<script>
  // The property values arrive as globals. They are read inside the draw loop, so a
  // change takes effect on the next frame.
  var background = "#1c2270";
  var head = "#ffe9a8";
  var trail = "#ff7a3c";
  var speed = 30;
  var glow = true;

  var stage = document.getElementById("stage");
  var ctx = stage.getContext("2d");
  var width = 320;
  var height = 200;

  // The trail is a list of places the head has been.
  var path = [];
  var x = 20;
  var y = height / 2;
  var dx = 2.4;
  var dy = 1.1;

  function draw() {
    // The background is painted over every frame, so the trail is drawn again each time.
    ctx.fillStyle = background;
    ctx.fillRect(0, 0, width, height);

    // The trail, oldest first, so the head ends up on top.
    for (var i = 0; i < path.length; i++) {
      var point = path[i];
      var fresh = (i + 1) / path.length; // 1 next to the head
      ctx.globalAlpha = fresh * 0.8;
      ctx.fillStyle = trail;
      var size = 2 + fresh * 6;
      ctx.beginPath();
      ctx.arc(point.x, point.y, size, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.globalAlpha = 1;

    // The head.
    ctx.fillStyle = head;
    ctx.beginPath();
    ctx.arc(x, y, 3, 0, Math.PI * 2);
    ctx.fill();

    if (glow) {
      ctx.globalAlpha = 0.25;
      ctx.beginPath();
      ctx.arc(x, y, 9, 0, Math.PI * 2);
      ctx.fill();
      ctx.globalAlpha = 1;
    }

    // Move on and remember where the head was.
    x += dx * (speed / 30);
    y += dy * (speed / 30);
    path.push({ x: x, y: y });
    if (path.length > 40) {
      path.shift();
    }

    // Bounce off the edges.
    if (x < 4 || x > width - 4) {
      dx = -dx;
    }
    if (y < 4 || y > height - 4) {
      dy = -dy;
    }

    window.requestAnimationFrame(draw);
  }

  window.requestAnimationFrame(draw);
</script>
```

Check it before you install it:

```
canvas-rgb effects check comet.html
```

The background is a lit blue on purpose: a near-black one fails `effects check --strict` and
the shipped-effect tile bar (see [The library tile](#the-library-tile)).

## Patterns

A pattern is the other kind of effect. It is a color for every LED of one device, in one frame
or several, not a picture. Paint it in the app on one of your devices, and a group plays it on
every device of that kind. The rest of this page is about the saved file, the ids and how a
pattern lands on a light; the app's editor is the way to build one, and
`canvas-rgb patterns save` takes one from a file.

### The file

Patterns live in one file in the data folder, beside `scenes.json` and `stacks.json`:

```
%APPDATA%\canvas-rgb\patterns.json
```

The file holds every pattern:

```json
{
  "schema_version": 1,
  "patterns": [
    {
      "id": "pattern:Intake",
      "built_on": { "led_count": 4, "arrangement": "ring" },
      "frames": [
        { "colors": ["#d21e28", "#000000", "#000000", "#000000"], "hold": 0 }
      ],
      "motion": { "type": "none" }
    }
  ]
}
```

- `id` is `pattern:` and the name. A save never renames: a new name is a new pattern. The
  routes that take an id accept the id or the bare name, ignoring case.
- `built_on` is the kind of device the pattern was built on: `led_count` and `arrangement`
  (`ring`, `strip`, `grid` or `single`), plus `grid` (`{ "width": 5, "height": 4 }`) for a
  grid. It is a snapshot; resizing or removing the device later does not change it.
- `frames` is a list of frames. A frame is `colors`, one color per LED in the order you see
  the device in, and `hold` in milliseconds (at most 600000, ten minutes). A pattern holds 1 to
  256 frames. One frame, or frames that add up to no time, show the first frame still.
- `motion` is `{ "type": "none" }`, or `{ "type": "spin", "turns_per_s": 0.25 }` to turn the
  pattern along the LEDs, at most 5 turns a second in either direction (negative turns the other
  way).
- A frame may carry `transition`, the way its colors pass to the next frame: `{"kind":"cut","ms":0,"easing":"linear"}` replaces them when the hold ends, and `{"kind":"fade","ms":300,"easing":"ease_in_out"}` blends them over 300 ms (at most 60000). A frame without one cuts. An unknown transition kind reads as `cut` and an unknown easing reads as `linear`, so a file from a later version still plays.
- `playback` is optional. Its `loop` value defaults to true: after the last frame the pattern goes back to the first. Set it to false to leave the last frame on the lights.
- Fields this version does not know are kept as they are, in a pattern, in its `built_on`
  (and its `grid`), its `playback` and each frame's `transition`, and in the file, so a
  file a later version wrote keeps every field when this version saves it again.

### The fit

Every device of a group is checked against `built_on` when the group plays the pattern. The
rules apply in this order:

1. **Exact**: the same LED count and the same arrangement. LED n gets color n.
2. **One LED**: the device has one LED. It takes the first color that is on, and stays off
   when every color is off. A pattern built on one LED of the same arrangement is Exact,
   and copies.
3. **Stretched**: the same arrangement and another count. Each LED takes the color of the
   pattern LED at the same position. On a ring, LED 0 stays at the top and a LED a quarter of
   the way round stays a quarter of the way round. On a strip, the first LED takes the first
   color and the last takes the last. A grid with another count is stretched in LED order
   for now; a two-dimensional fit is a later release.
4. **Other shape**: another arrangement. Laid along the LED order by the strip rule, whatever
   the two shapes are. Equal counts copy, LED for LED.

Nothing is refused. The open group says how each device landed: "Stretched", "Built for a
different shape" or "One LED shows the first color".

### How a group plays one

A group plays a pattern as it plays any effect: its effect is the pattern's id. By default every
device of the group shows the whole pattern (**Each light**). The group can instead run it once
through all its lights' LEDs as **One ring** or **One line**, in the order of its device list.
The group's mode does nothing while a pattern plays (the app hides the control, and the saved
mode is kept for when the group plays a canvas effect again). Group brightness, then global brightness, warmth and white balance apply
exactly as they do to a canvas effect.

Editing a saved pattern changes every group that plays it, at once. A pattern a group of any
scene plays is only deleted with `?force=true`; the refusal names the scenes, and a forced
delete leaves that group dark and says why.
