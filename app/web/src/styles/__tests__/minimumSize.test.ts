// The editor window has one minimum size (#934): the Tauri window stops at
// 900x600 (app/src-tauri/src/editor.rs), so a viewport media query that can
// only apply below that size is unreachable phone layout. This test holds
// both halves of the decision: the window minimum itself, and that no editor
// stylesheet or media-query call targets a viewport below it. Container
// queries are not checked: a container is a pane inside the window (the page
// pane is 788 px wide in a 900 px window, and narrower with a wide rail or
// split panes), so a small container can occur at any window size.

import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");

function files(dir: string, ext: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? files(join(dir, e.name), ext) : e.name.endsWith(ext) ? [join(dir, e.name)] : [],
  );
}

const editorRs = read("../src-tauri/src/editor.rs");
const minMatch = /\.min_inner_size\(([\d.]+),\s*([\d.]+)\)/.exec(editorRs);
const MIN_W = minMatch ? Number(minMatch[1]) : NaN;
const MIN_H = minMatch ? Number(minMatch[2]) : NaN;

/** A media-query length in px. em and rem in a media query resolve against the initial font
 *  size, 16 px, whatever the page sets. */
const toPx = (value: string, unit: string) => Number(value) * (unit === "px" ? 1 : 16);

/** Does this media condition only hold below the minimum window, so it can never match?
 *  `max-width: 900px` and `width <= 900px` still hold at exactly 900 and are reachable;
 *  `width < 900px` never holds, because the window stops at 900. */
function belowMinimum(cond: string): boolean {
  const min = (axis: string) => (axis === "width" ? MIN_W : MIN_H);
  for (const [, axis, value, unit] of cond.matchAll(/max-(width|height):\s*([\d.]+)(px|em|rem)/g)) {
    if (toPx(value!, unit!) < min(axis!)) return true;
  }
  for (const [, axis, value, unit] of cond.matchAll(/(width|height)\s*<=\s*([\d.]+)(px|em|rem)/g)) {
    if (toPx(value!, unit!) < min(axis!)) return true;
  }
  for (const [, axis, value, unit] of cond.matchAll(/(width|height)\s*<\s*([\d.]+)(px|em|rem)/g)) {
    if (toPx(value!, unit!) <= min(axis!)) return true;
  }
  return false;
}

/** The body of every `@media` block whose condition is exactly `cond`, brace-matched. */
function mediaBodies(css: string, cond: string): string[] {
  const bodies: string[] = [];
  const re = new RegExp(`@media\\s*${cond}\\s*\\{`, "g");
  for (const m of css.matchAll(re)) {
    let depth = 1;
    let j = m.index + m[0].length;
    while (j < css.length && depth > 0) {
      if (css[j] === "{") depth += 1;
      else if (css[j] === "}") depth -= 1;
      j += 1;
    }
    bodies.push(css.slice(m.index + m[0].length, j - 1));
  }
  return bodies;
}

const srcRoot = resolve(process.cwd(), "src");
const rel = (file: string) => file.replace(srcRoot, "src");

function lineOf(text: string, index: number) {
  return text.slice(0, index).split("\n").length;
}

describe("the editor's one minimum size (#934)", () => {
  it("holds the window minimum at 900x600", () => {
    expect([MIN_W, MIN_H]).toEqual([900, 600]);
  });

  it("no editor @media rule targets a viewport below the minimum", () => {
    const offenders: string[] = [];
    for (const file of files(srcRoot, ".css")) {
      const css = readFileSync(file, "utf8").replace(/\r\n/g, "\n").replace(/\/\*[\s\S]*?\*\//g, "");
      for (const m of css.matchAll(/@media\s+([^{]+)\{/g)) {
        const cond = m[1] ?? "";
        if (belowMinimum(cond)) {
          offenders.push(`${rel(file)}:${lineOf(css, m.index)} @media ${cond.trim()}`);
        }
      }
    }
    expect(offenders).toEqual([]);
  });

  it("no matchMedia or useMediaQuery call targets a viewport below the minimum", () => {
    const offenders: string[] = [];
    const sources = [...files(srcRoot, ".ts"), ...files(srcRoot, ".tsx")].filter(
      (f) => !f.includes("__tests__") && !f.includes(join("src", "test")),
    );
    for (const file of sources) {
      const text = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
      for (const m of text.matchAll(/(?:matchMedia|useMediaQuery)\(\s*["'`]([^"'`]+)["'`]/g)) {
        const cond = m[1] ?? "";
        if (belowMinimum(cond)) {
          offenders.push(`${rel(file)}:${lineOf(text, m.index)} ${cond}`);
        }
      }
    }
    expect(offenders).toEqual([]);
  });

  it("at exactly the minimum width, Help puts the setup checklist and links above the long report (A-322)", () => {
    const css = read("src/styles/app.css").replace(/\/\*[\s\S]*?\*\//g, "");
    const bodies = mediaBodies(css, String.raw`\(max-width:\s*900px\)`);
    const helpBlocks = bodies.filter((b) => b.includes(".help-grid"));
    expect(helpBlocks.length).toBeGreaterThan(0);
    for (const block of helpBlocks) {
      expect(block).toMatch(/\.help-side\s*\{[^}]*order:\s*-1/);
    }
  });
});
