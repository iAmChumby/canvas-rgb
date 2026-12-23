// Class guard for #714 (the second `cause:design-drift` bug after #373): styling that reaches the
// screen without going through the design system. This test reads the source and fails on:
//
//   1. a `var(--name)` with no fallback that nothing defines (the code pane asked for `--mono`,
//      so it was silently drawn in the proportional face);
//   2. a `font-family` or `font` (stylesheet, style object or canvas) that names a face;
//   3. a DOM `title` attribute: Windows draws it in its own face and colors (#882; use `data-tip`,
//      components/AppTooltip.tsx). `<iframe title>` and a component prop named `title` pass;
//   4. a new hex or rgb() literal outside tokens.css. Each file that has some is listed with its
//      count (they are tokens of their own, mask stops, or a light's data); the count only shrinks.
//
// It reads text, not the cascade: a library's own stylesheet, what an element inherits and what the
// browser draws by default are `tools/font-check.mjs`'s job (fonts only). It does not see named
// colours, `oklch()` and the other colour functions, radii, shadows, spacing or durations; the
// colour count lets one literal be swapped for another, and raising a number is for review.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import ts from "typescript";
import { describe, expect, it } from "vitest";

const ROOT = process.env.TOKEN_GUARD_ROOT ?? resolve(process.cwd(), "src");

/** Colour literals per file, comments excluded. Lower a number when you remove one. */
const COLOURS: Record<string, number> = {
  "components/ColorPicker.tsx": 2, "lib/color.ts": 1, "lib/demo.ts": 20, "lib/demoEffects.ts": 10,
  "lib/demoStacks.ts": 12, "lib/fixtures.ts": 32, "lib/gradient.ts": 1, "lib/peripheralFixtures.ts": 12,
  "lib/spin.ts": 2, "lib/stackFrame.ts": 5, "styles/app.css": 93, "styles/hardware.css": 12,
  "views/chain/ChainRow.tsx": 1, "views/chain/LitAnswers.tsx": 1, "views/chain/PartRow.tsx": 1,
  "views/chain/RunDrawing.tsx": 1, "views/chain/partColours.ts": 12, "views/chain/split.ts": 1,
  "views/chain/useChainSetup.ts": 2, "views/effects/Stage.tsx": 2, "views/effects/blankEffect.ts": 3,
  "views/patterns/DotCanvas.tsx": 4, "views/patterns/patterns.module.css": 1, "views/scenes/LedRun.tsx": 2,
};

/** Rules no component uses any more, whose variable nobody sets: listed, not fixed. */
const DEAD_VARS = ["styles/app.css: --zc", "views/editor/onboarding.module.css: --i"];

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return e.name === "__tests__" || e.name === "proto" ? [] : sources(path);
    return /\.(css|tsx?)$/.test(e.name) && !/\.test\./.test(e.name) ? [path] : [];
  });
}

const files = sources(ROOT).map((path) => ({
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
    expect([...new Set(missing)]).toEqual(DEAD_VARS);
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
});

/** DOM `title`s left, per file. DevicesView.tsx and views/chain/ wait for #715, which rebuilds them. */
const NATIVE_TITLES: Record<string, number> = { "views/DevicesView.tsx": 1 };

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
      if (/\.title$/.test(left) && left !== "document.title" && left !== "this.title") hit(node);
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

  it("no DOM title attribute in the source, beyond the files waiting for #715", () => {
    const found: Record<string, number> = {};
    for (const { name } of files) {
      if (!/\.tsx?$/.test(name)) continue;
      const lines = nativeTitles(name, readFileSync(join(ROOT, name), "utf8"));
      if (lines.length > (NATIVE_TITLES[name] ?? 0)) found[`${name}:${lines.join(",")}`] = lines.length;
    }
    expect(found).toEqual({});
  });
});
