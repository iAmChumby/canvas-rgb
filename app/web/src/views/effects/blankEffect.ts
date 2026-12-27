// Starting points for a new effect (D2.3, #1161): the blank file, the four editable HTML
// starter templates, and the names a copy gets.
//
// The blank is the file docs/effects.md shows: one canvas, two properties and a draw loop that
// moves. It is deliberately small enough to read in the pane before the first keystroke.

import { STARTER_SOURCES } from "@/views/effects/starterEffects.generated";

export interface StarterEffect {
  key: "gradient" | "particles" | "fire" | "sound-reactive";
  title: string;
  summary: string;
  fileName: string;
  source: string;
  thumb: string;
  needsAudio?: boolean;
}

/** The four editable HTML starter templates offered in New effect (#1161). */
export const STARTER_EFFECTS: ReadonlyArray<StarterEffect> = [
  {
    key: "gradient",
    title: "Gradient",
    summary: "Moving two-color blend",
    fileName: STARTER_SOURCES.gradient.fileName,
    source: STARTER_SOURCES.gradient.source,
    thumb: STARTER_SOURCES.gradient.thumb,
  },
  {
    key: "particles",
    title: "Particles",
    summary: "Drifting glowing sparks",
    fileName: STARTER_SOURCES.particles.fileName,
    source: STARTER_SOURCES.particles.source,
    thumb: STARTER_SOURCES.particles.thumb,
  },
  {
    key: "fire",
    title: "Fire",
    summary: "Rising ember columns",
    fileName: STARTER_SOURCES.fire.fileName,
    source: STARTER_SOURCES.fire.source,
    thumb: STARTER_SOURCES.fire.thumb,
  },
  {
    key: "sound-reactive",
    title: "Sound-reactive",
    summary: "Bars that follow PC audio; glows softly when silent",
    fileName: STARTER_SOURCES["sound-reactive"].fileName,
    source: STARTER_SOURCES["sound-reactive"].source,
    thumb: STARTER_SOURCES["sound-reactive"].thumb,
    needsAudio: true,
  },
];

/** What New effect > Blank opens: the minimal file from docs/effects.md. */
export const BLANK_EFFECT = `<!doctype html>
<head>
  <title>My effect</title>
  <meta description="One line about what the effect does." />
  <meta property="ink" label="Ink" type="color" default="#8fb4e8" />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="30" />
</head>
<body style="margin: 0; padding: 0">
  <canvas id="stage" width="320" height="200"></canvas>
</body>
<script>
  // The property values arrive as globals. Read them inside the draw loop, not once at load.
  var ink = "#8fb4e8";
  var speed = 30;

  var stage = document.getElementById("stage");
  var ctx = stage.getContext("2d");
  var t = 0;

  function draw() {
    ctx.fillStyle = "#07080b";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = ink;
    var x = 160 + 120 * Math.sin(t / (140 - speed));
    ctx.beginPath();
    ctx.arc(x, 100, 26, 0, Math.PI * 2);
    ctx.fill();
    t += 1;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>
`;

/** The file name without its extension: `ink-drop.html` -> `ink-drop`. */
export function fileStem(fileName: string): string {
  return fileName.replace(/\.html$/i, "");
}

/** The effect id a file name would have. */
export function idOfFile(fileName: string): string {
  return `html:${fileStem(fileName)}`;
}

/** `Ink Drop` -> `ink-drop`: the file name a title suggests when a new file needs one. */
export function slugOf(name: string): string {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return slug.length > 0 ? slug : "effect";
}

/** A typed name as title text: `&`, `<` and `>` would corrupt the one line it lands on. */
function escapeTitle(title: string): string {
  return title.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

/** The title text as a person reads it: the escapes above, undone once (`&amp;` last). */
function unescapeTitle(text: string): string {
  return text
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;|&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

/** The title a source declares, or "" when it has none. */
export function titleOf(source: string): string {
  const raw = /<title[^>]*>([\s\S]*?)<\/title>/i.exec(source)?.[1]?.trim() ?? "";
  return unescapeTitle(raw);
}

/**
 * The same source with its title replaced (or one inserted after `<head>`). An unclosed
 * title opening is repaired into a well-formed element, and the stale text after it, up
 * to the next tag, is dropped with it so no stray title text is left in the markup. With
 * neither a title nor a `<head>` the source comes back unchanged, so a caller can say
 * there is nowhere to put the name instead of writing nothing in silence (#731).
 */
export function withTitle(source: string, title: string): string {
  const escaped = escapeTitle(title);
  if (/<title[^>]*>[\s\S]*?<\/title>/i.test(source)) {
    return source.replace(/<title([^>]*)>[\s\S]*?<\/title>/i, (_whole, attrs: string) => `<title${attrs}>${escaped}</title>`);
  }
  if (/<title[^>]*>[\s\S]*?(?=<|$)/i.test(source)) {
    return source.replace(/<title([^>]*)>[\s\S]*?(?=<|$)/i, (_whole, attrs: string) => `<title${attrs}>${escaped}</title>`);
  }
  return source.replace(/<head[^>]*>/i, (head) => `${head}\n  <title>${escaped}</title>`);
}

/** A file name that is not in the library yet: `ink-drop copy.html`, `ink-drop copy 2.html`. */
export function copyFileName(from: string, takenIds: string[]): string {
  const stem = fileStem(from);
  const taken = new Set(takenIds.map((id) => id.toLowerCase()));
  let candidate = `${stem} copy.html`;
  let n = 2;
  while (taken.has(idOfFile(candidate).toLowerCase())) {
    candidate = `${stem} copy ${n}.html`;
    n += 1;
  }
  return candidate;
}

/**
 * The file name a new effect's name derives, free in the library: `Ink Drop` ->
 * `ink-drop.html`, then `ink-drop 2.html` when the plain one is taken (#731).
 */
export function fileNameForName(name: string, takenIds: string[]): string {
  const stem = slugOf(name);
  const taken = new Set(takenIds.map((id) => id.toLowerCase()));
  let candidate = `${stem}.html`;
  let n = 2;
  while (taken.has(idOfFile(candidate).toLowerCase())) {
    candidate = `${stem} ${n}.html`;
    n += 1;
  }
  return candidate;
}

/** A blank file's name that is not in the library yet: `my-effect.html`, `my-effect 2.html`. */
export function blankFileName(takenIds: string[]): string {
  const taken = new Set(takenIds.map((id) => id.toLowerCase()));
  let candidate = "my-effect.html";
  let n = 2;
  while (taken.has(idOfFile(candidate).toLowerCase())) {
    candidate = `my-effect ${n}.html`;
    n += 1;
  }
  return candidate;
}

/** A name no effect in the library has, to offer for one whose name is taken. */
export function freeName(name: string, taken: { id: string; name: string }[]): string {
  const names = new Set(taken.map((e) => e.name.toLowerCase()));
  const ids = new Set(taken.map((e) => e.id.toLowerCase()));
  // Room for the number inside the field's 40 characters.
  const base = name.slice(0, 36).trim();
  let n = 2;
  while (names.has(`${base} ${n}`.toLowerCase()) || ids.has(idOfFile(`${slugOf(`${base} ${n}`)}.html`).toLowerCase())) n += 1;
  return `${base} ${n}`;
}
