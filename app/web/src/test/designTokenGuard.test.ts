// Class guard for #714 (the second `cause:design-drift` bug after #373): styling that reaches the
// screen without going through the design system. This test reads the source and fails on:
//
//   1. a `var(--name)` with no fallback that nothing defines (the code pane asked for `--mono`,
//      so it was silently drawn in the proportional face);
//   2. a `font-family` or `font` (stylesheet, style object or canvas) that names a face;
//   3. a DOM `title` attribute: Windows draws it in its own face and colors (#882; use `data-tip`,
//      components/AppTooltip.tsx). `<iframe title>` and a component prop named `title` pass;
//   4. a new hex or rgb() literal outside tokens.css. Each file that has some is listed with its
//      count (they are tokens of their own, mask stops, or a light's data); the count only shrinks;
//   5. a raw type size, radius, duration or delay (#883), a named color, and `oklch()` and the
//      other color functions. What stays is listed in RAW, one line each with its reason.
//
// It reads text, not the cascade: a library's own stylesheet, what an element inherits and what the
// browser draws by default are `tools/font-check.mjs`'s job (fonts only). It does not see shadows
// or spacing, an SVG drawing's own `rx`/`ry`, or a time handed to a timer; the color count lets
// one literal be swapped for another, and raising a number is for review.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import ts from "typescript";
import { describe, expect, it } from "vitest";

const ROOT = process.env.TOKEN_GUARD_ROOT ?? resolve(process.cwd(), "src");

/** Colour literals per file, comments excluded. Lower a number when you remove one. */
const COLOURS: Record<string, number> = {
  "components/ColorPicker.tsx": 2, "lib/color.ts": 1, "lib/demo.ts": 20, "lib/demoEffects.ts": 4,
  "lib/demoScenarios.ts": 1, "lib/demoStacks.ts": 12, "lib/fixtures.ts": 32, "lib/gradient.ts": 1, "lib/peripheralFixtures.ts": 12,
  "lib/spin.ts": 2, "lib/stackFrame.ts": 5, "styles/app.css": 61, "styles/hardware.css": 12,
  "views/chain/LitAnswers.tsx": 1, "views/chain/PartRow.tsx": 1,
  "views/chain/RunDrawing.tsx": 1, "views/chain/partColours.ts": 12, "views/chain/split.ts": 1,
  "views/chain/useChainSetup.ts": 2, "views/effects/Stage.tsx": 2, "views/effects/blankEffect.ts": 3,
  "views/patterns/DotCanvas.tsx": 4, "views/patterns/patterns.module.css": 1, "views/scenes/LedRun.tsx": 2,
};

/** Named colors and the color functions that skip the hex/rgb/hsl patterns. */
const NAMED =
  "white|black|red|green|blue|yellow|orange|purple|pink|gray|grey|silver|cyan|magenta|teal|navy|gold|maroon|olive|lime|aqua|fuchsia|rebeccapurple";
const COLOUR_FNS = /\b(?:oklch|oklab|lch|lab|hwb|color|device-cmyk)\(\s*(?:[\d.]|from\b|srgb|display-p3)/g;

const LENGTH = /(?<![\w.#-])(?!0(?:px|r?em|pt)\b)\d*\.?\d+(?:px|r?em|pt)\b/;
const TIME = /(?<![\w.#-])(?!(?:0|0\.01)m?s\b)\d*\.?\d+m?s\b/;

/** Each raw type size, radius, duration and named color in one file, as `property: value`. */
export function rawValues(name: string, text: string): string[] {
  const out: string[] = [];
  const add = (prop: string, value: string) => out.push(`${prop}: ${value.replace(/\s+/g, " ").trim()}`);
  if (name.endsWith(".css")) {
    for (const [, prop, value] of text.matchAll(/(?<=[;{}]\s*)(-?-?[a-zA-Z][\w-]*)\s*:\s*([^;{}]+)(?=[;}])/g)) {
      const p = prop!.toLowerCase();
      // A step inside a token is derived from it: calc(var(--r-md) - 3px).
      const v = value!.replace(/calc\(\s*var\(--[\w-]+\)\s*[-+]\s*\d+px\s*\)/g, "");
      // What follows the slash of a `font` shorthand is the line height, not the size.
      if ((p === "font" || p === "font-size") && LENGTH.test(v.split("/")[0]!)) add(p, value!);
      // A circle (50%) and a pill (999px) are shapes, not a step of the radius scale.
      if (p.endsWith("radius") && LENGTH.test(v.replace(/\b999px\b/g, ""))) add(p, value!);
      if (/^(?:transition|animation)(?:-duration|-delay)?$|^--/.test(p) && TIME.test(v)) add(p, value!);
      if (new RegExp(`(?<![\\w-])(?:${NAMED})(?![\\w-])`, "i").test(v.replace(/(["']).*?\1|var\([^)]*\)/g, ""))) add(p, value!);
    }
  } else {
    // A style object, a JSX attribute or a canvas context. A bare number is a length or a time in ms.
    const style =
      /\b(fontSize|font|borderRadius|transition(?:Duration|Delay)?|animation(?:Duration|Delay)?|duration|delay)\s*[:=]\s*\{?\s*(\d*\.?\d+\b|"[^"\n]*"|'[^'\n]*'|`[^`\n]*`)/g;
    for (const [, prop, value] of text.matchAll(style)) {
      const raw = /^["'`]/.test(value!) ? LENGTH.test(value!) || TIME.test(value!) : Number(value) !== 0;
      if (raw) add(prop!, value!);
    }
    const named = new RegExp(
      `\\b(color|background(?:Color)?|borderColor|fill|stroke|stopColor|fillStyle|strokeStyle|shadowColor)\\s*[:=]\\s*\\{?\\s*["'\`](?:${NAMED})["'\`]`,
      "gi",
    );
    for (const m of text.matchAll(named)) add(m[1]!, m[0].slice(m[0].search(/["'`]/)));
  }
  for (const m of text.matchAll(COLOUR_FNS)) add("color function", m[0]);
  return out;
}

/** The raw values that stay, each with how many times it appears and why. A count only shrinks. */
const RAW: Record<string, [number, string]> = {
  "components/ThumbState.module.css | animation: thumb-sweep 1800ms ease-in-out infinite": [1, "a loop's own period, not a step of the UI motion scale"],
  "styles/motion.css | animation: canvas-spin 900ms linear infinite": [1, "a loop's own period, not a step of the UI motion scale"],
  "styles/update.css | animation: upd-slot-wait 800ms linear infinite": [1, "a loop's own period, not a step of the UI motion scale"],
  "views/devices/devices.module.css | animation: pulse 1s var(--ease) infinite alternate": [1, "a loop's own period, not a step of the UI motion scale (#715)"],
  "views/devices/devices.module.css | border-radius: 2px": [1, "left for the Devices rework (#715)"],
  "styles/hardware.css | animation: knob-on 300ms var(--ease) both": [1, "the knob and thumb smear (#375): two edges timed against each other"],
  "styles/hardware.css | animation: knob-off 300ms var(--ease) both": [1, "the knob and thumb smear (#375): two edges timed against each other"],
  "styles/hardware.css | transition: transform 300ms var(--ease), background-color var(--release) var(--ease)": [1, "the knob and thumb smear (#375): two edges timed against each other"],
  "styles/hardware.css | transition: left 300ms var(--ease), right 300ms var(--ease), height var(--dur) var(--ease)": [1, "the knob and thumb smear (#375): two edges timed against each other"],
  "styles/hardware.css | transition: left 320ms var(--ease) 40ms, right 200ms var(--ease), height var(--dur) var(--ease)": [1, "the knob and thumb smear (#375): two edges timed against each other"],
  "styles/hardware.css | transition: left 200ms var(--ease), right 320ms var(--ease) 40ms, height var(--dur) var(--ease)": [1, "the knob and thumb smear (#375): two edges timed against each other"],
  "views/editor/onboarding.module.css | animation: greetIn 1200ms var(--ease) both": [1, "onboarding's one-off greeting choreography"],
  "views/editor/onboarding.module.css | animation: wait 1200ms var(--ease) infinite": [1, "a loop's own period, not a step of the UI motion scale"],
  "views/editor/onboarding.module.css | animation-delay: 120ms": [1, "the waiting dots' phase within their loop"],
  "views/editor/onboarding.module.css | animation-delay: 240ms": [1, "the waiting dots' phase within their loop"],
  "views/editor/onboarding.module.css | animation-delay: 360ms": [1, "the waiting dots' phase within their loop"],
  "views/editor/onboarding.module.css | animation-delay: 480ms": [1, "the waiting dots' phase within their loop"],
  "views/editor/onboarding.module.css | font-size: 64px": [1, "the hello, a display size used nowhere else"],
  "views/editor/onboarding.module.css | font-size: 52px": [1, "the hello at a narrow width"],
  "styles/app.css | font: 500 8px var(--fm)": [1, "text in the desk drawing's own units"],
  "styles/app.css | border-radius: 1px": [1, "a hairline mark"],
  "views/patterns/patterns.module.css | border-radius: 1px": [1, "a hairline mark"],
  "views/scenes/groupReorder.module.css | border-radius: 1px": [1, "a hairline mark"],
  "views/scenes/stripReorder.module.css | border-radius: 1px": [1, "a hairline mark"],
};

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return e.name === "__tests__" || e.name === "proto" ? [] : sources(path);
    return /\.(css|tsx?)$/.test(e.name) && !/\.test\./.test(e.name) ? [path] : [];
  });
}

// Effect HTML files copied whole for the demo (#929) and the New effect starter templates (#1161):
// effect code with colors of its own, not the editor's styling.
const EFFECT_SOURCES = ["stockEffects.generated.ts", "starterEffects.generated.ts"];

const files = sources(ROOT).filter((path) => !EFFECT_SOURCES.some((s) => path.endsWith(s))).map((path) => ({
  name: relative(ROOT, path).replace(/\\/g, "/"),
  // Line comments first: a `/*` inside one would open a block that hides the code under it.
  text: readFileSync(path, "utf8")
    .replace(/^\s*\/\/.*$/gm, "")
    .replace(/\/\*[\s\S]*?\*\//g, " "),
}));
const css = files.filter((f) => f.name.endsWith(".css"));

describe("the design tokens (#714)", () => {
  it("every var() without a fallback names something that is defined", () => {
    const defined = new Set<string>();
    for (const { text } of files) {
      // A declaration, a style object's key (`["--x" as string]:`) or setProperty.
      for (const m of text.matchAll(/(--[\w-]+)(?:["'](?: as string)?\])?["']?\s*:/g)) defined.add(m[1]!);
      for (const m of text.matchAll(/\[["'](--[\w-]+)["']\]\s*=/g)) defined.add(m[1]!);
      for (const m of text.matchAll(/setProperty\(\s*["'](--[\w-]+)/g)) defined.add(m[1]!);
    }
    const missing = files.flatMap(({ name, text }) =>
      [...text.matchAll(/var\(\s*(--[\w-]+)\s*\)/g)].filter((m) => !defined.has(m[1]!)).map((m) => `${name}: ${m[1]}`),
    );
    expect([...new Set(missing)]).toEqual([]);
  });

  it("nothing names a face of its own", () => {
    // `cs.` is a computed style read back off an element (shell/barFit.ts measures with it).
    const ours = /var\(--f[um]\)|^["']?inherit|\$\{cs\./;
    const named = files
      .filter((f) => f.name !== "styles/tokens.css")
      .flatMap(({ name, text }) => {
        const declared = name.endsWith(".css")
          ? // A `font` shorthand always names a face, so it must be a token's.
            text.matchAll(/(?<![\w-])font(?:-family)?\s*:\s*([^;}]+)/g)
          : // A style object, a JSX attribute or a canvas context.
            text.matchAll(/\b(?:fontFamily|font)\s*[:=]\s*\{?\s*(["'`][^"'`\n]*["'`])/g);
        return [...declared].filter((m) => !ours.test(m[1]!.trim())).map((m) => `${name}: ${m[0].trim()}`);
      });
    expect(named).toEqual([]);
  });

  it("no new colour literal outside tokens.css", () => {
    const found: Record<string, number> = {};
    for (const { name, text } of files) {
      if (name === "styles/tokens.css") continue;
      const hits = text.match(/(?<![\w&])#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b|\b(?:rgba?|hsla?)\(\s*\d/g);
      if (hits) found[name] = hits.length;
    }
    expect(found).toEqual(COLOURS);
  });

  it("no raw type size, radius, duration or named color outside tokens.css (#883)", () => {
    const found: Record<string, number> = {};
    for (const { name, text } of files) {
      if (name === "styles/tokens.css") continue;
      for (const hit of rawValues(name, text)) found[`${name} | ${hit}`] = (found[`${name} | ${hit}`] ?? 0) + 1;
    }
    expect(found).toEqual(Object.fromEntries(Object.entries(RAW).map(([key, [count]]) => [key, count])));
  });
});

/** Gaps, margins and paddings typed by hand. 1px is a hairline; an `em` follows its own text. */
function rawSpacing(name: string, text: string): string[] {
  const out: string[] = [];
  const add = (hit: string) => out.push(`${name} | ${hit.replace(/\s+/g, " ").trim()}`);
  if (name.endsWith(".css")) {
    for (const [, , prop, value] of text.matchAll(/(^|[;{\s])((?:row-|column-)?gap|(?:padding|margin)(?:-[a-z-]+)?)\s*:\s*([^;}]+)/g))
      if (/(?<![\w.])(?!1px)\d*\.?\d*[1-9]\d*px\b|(?<![\w.])(?!1px)[1-9]\d*px\b/.test(value!)) add(`${prop}: ${value}`);
  } else if (name.endsWith(".tsx")) {
    for (const [, prop, value] of text.matchAll(/\b((?:row|column)?[gG]ap|(?:padding|margin)[A-Za-z]*):\s*(-?[1-9]\d*(?:\.\d+)?|"[^"\n]*\d(?:px|rem)[^"\n]*")(?=\s*[,}\n])/g)) add(`${prop}: ${value}`);
  }
  return out;
}

/** The typed offsets that stay, each with its reason. Geometry only: a gap is a step of the scale. */
const SPACING: Record<string, string> = {
  "styles/app.css | margin: -7px 0 0 -7px": "centers a 14px handle on its point",
  "styles/app.css | margin: -10px 0 0 -5px": "centers the hue handle on its point",
  "styles/app.css | margin: -22px 0 0 -22px": "centers the 44px angle grip on its point",
  "styles/app.css | margin-top: -28px": "centers a layer's hit area on its key",
  "styles/app.css | margin-top: calc((var(--t14) * 1.45 - 8px) / 2)": "centers an 8px dot on the first line",
  "styles/presets.css | margin: calc((var(--t15) * 1.45 - 24px) / 2) 0": "half the difference between a 24px field and its line",
  "styles/app.css | padding-right: 88px": "the width of the action that lies in the corner",
  "views/patterns/patterns.module.css | padding: 44px var(--s3) var(--s3)": "the height of the keys that lie over the stage",
  "components/AppTooltip.tsx | gap: 6": "a number the bubble's placement adds to",
  "shell/Rail.tsx | gap: 10": "a number the bubble's placement adds to",
};

describe("spacing comes from the scale (docs/ui-rules.md)", () => {
  it("no gap, margin or padding is typed by hand", () => {
    const found = new Set(files.flatMap(({ name, text }) => (name === "styles/tokens.css" ? [] : rawSpacing(name, text))));
    expect([...found].sort()).toEqual(Object.keys(SPACING).sort());
  });

  it("the rule can fail, and passes the scale", () => {
    expect(rawSpacing("a.css", ".a { gap: 10px; }")).toHaveLength(1);
    expect(rawSpacing("a.css", ".a { margin: 0 auto 6px; }")).toHaveLength(1);
    expect(rawSpacing("a.tsx", "style={{ marginTop: 12 }}")).toHaveLength(1);
    expect(rawSpacing("a.css", ".a { gap: var(--s2) 0; padding: 1px var(--s1); width: 40px; }")).toEqual([]);
    expect(rawSpacing("a.tsx", 'style={{ gap: "var(--s2)", margin: 0 }}')).toEqual([]);
  });
});

describe("each raw-value rule can fail (#883)", () => {
  it.each([
    ["a.css", ".a { font-size: 13px; }"],
    ["a.css", ".a { font: 500 13px / 1 var(--fm); }"],
    ["a.css", ".a {\n  border-top-left-radius: 6px;\n}"],
    ["a.css", ".a { transition:\n  color var(--dur) var(--ease),\n  left 260ms; }"],
    ["a.css", ".a { animation-delay: .2s; }"],
    ["a.css", ".a { --press: 60ms; }"],
    ["a.css", ".a { color: color-mix(in srgb, var(--a1), black); }"],
    ["a.css", ".a { color: oklch(0.7 0.1 200); }"],
    ["a.tsx", "<p style={{ fontSize: 14 }} />"],
    ["a.tsx", "<text fontSize={14} />"],
    ["a.tsx", 'const t = { borderRadius: "6px" };'],
    ["a.tsx", "el.animate(frames, { duration: 200 });"],
    ["a.tsx", '<rect fill="white" />'],
  ])("fails %s: %s", (name, text) => {
    expect(rawValues(name, text)).toHaveLength(1);
  });

  it("passes tokens, shapes and line heights", () => {
    const ok = `.a { font: 400 var(--t14) / 18px var(--fu); border-radius: calc(var(--r-md) - 3px); white-space: nowrap; }
      .b { border-radius: 999px; transition: visibility 0s linear var(--dur); animation-duration: 0.01ms !important; }
      .c { border-radius: 50%; font-size: 0; }`;
    expect(rawValues("a.css", ok)).toEqual([]);
  });
});

/** Lines of a source file that put a `title` on a DOM element, so Windows draws the tooltip. */
function nativeTitles(name: string, text: string): number[] {
  const file = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const lines: number[] = [];
  const hit = (node: ts.Node) => lines.push(file.getLineAndCharacterOfPosition(node.getStart()).line + 1);
  const visit = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && node.name.getText() === "title") {
      const tag = node.parent.parent.tagName.getText();
      // A lower-case tag is a DOM element; `Link` hands its attributes to an `<a>`.
      if ((/^[a-z]/.test(tag) && tag !== "iframe") || tag === "Link") hit(node);
    }
    // `el.title = …` and `el.setAttribute("title", …)`. The window's own title is not a tooltip.
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken) {
      const left = node.left.getText();
      // `s.title` in the demo's schema data is a section's heading, not a DOM node's tooltip.
      if (/\.title$/.test(left) && left !== "document.title" && left !== "this.title" &&
          !(name === "lib/demoScenarios.ts" && left === "s.title")) hit(node);
    }
    if (ts.isCallExpression(node) && /\.setAttribute$/.test(node.expression.getText())) {
      if (node.arguments[0]?.getText().slice(1, -1) === "title") hit(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(file);
  return lines;
}

describe("tooltips are the app's own (#882)", () => {
  it("catches a DOM title and passes an iframe and a component prop", () => {
    const bad = `const a = <b title="x" />; el.title = "x"; el.setAttribute("title", "x"); <Link title="x" />;`;
    expect(nativeTitles("a.tsx", bad)).toHaveLength(4);
    expect(nativeTitles("b.tsx", `const a = <iframe title="x" />; const b = <Panel title="x" />; document.title = "x";`)).toEqual([]);
  });

  it("no DOM title attribute in the source", () => {
    const found: Record<string, number> = {};
    for (const { name } of files) {
      if (!/\.tsx?$/.test(name)) continue;
      const lines = nativeTitles(name, readFileSync(join(ROOT, name), "utf8"));
      if (lines.length > 0) found[`${name}:${lines.join(",")}`] = lines.length;
    }
    expect(found).toEqual({});
  });
});
