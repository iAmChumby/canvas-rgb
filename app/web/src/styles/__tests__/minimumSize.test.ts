// The editor window has one minimum size (#934): the Tauri window stops at
// 900x600 (app/src-tauri/src/editor.rs), so a viewport media query that can
// only apply below that size is unreachable phone layout. This test holds
// both halves of the decision: the window minimum itself, and that no editor
// stylesheet targets a viewport below it. Container queries are not checked:
// a container is a pane inside the window (the page pane is 788 px wide in a
// 900 px window, and narrower with a wide rail or split panes), so a small
// container can occur at any window size.

import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");

function cssFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? cssFiles(join(dir, e.name)) : e.name.endsWith(".css") ? [join(dir, e.name)] : [],
  );
}

const editorRs = read("../src-tauri/src/editor.rs");
const minMatch = /\.min_inner_size\(([\d.]+),\s*([\d.]+)\)/.exec(editorRs);
const MIN_W = minMatch ? Number(minMatch[1]) : NaN;
const MIN_H = minMatch ? Number(minMatch[2]) : NaN;

describe("the editor's one minimum size (#934)", () => {
  it("holds the window minimum at 900x600", () => {
    expect([MIN_W, MIN_H]).toEqual([900, 600]);
  });

  it("no editor @media rule targets a viewport below the minimum", () => {
    const offenders: string[] = [];
    for (const file of cssFiles(resolve(process.cwd(), "src"))) {
      const css = readFileSync(file, "utf8").replace(/\r\n/g, "\n").replace(/\/\*[\s\S]*?\*\//g, "");
      for (const m of css.matchAll(/@media\s+([^{]+)\{/g)) {
        const cond = m[1] ?? "";
        const below = [...cond.matchAll(/max-(width|height):\s*([\d.]+)px/g)].find(([, axis, px]) =>
          axis === "width" ? Number(px) < MIN_W : Number(px) < MIN_H,
        );
        if (below) {
          const line = css.slice(0, m.index).split("\n").length;
          offenders.push(`${file.replace(resolve(process.cwd()), "")}:${line} @media ${cond.trim()}`);
        }
      }
    }
    expect(offenders).toEqual([]);
  });

  it("at exactly the minimum width, Help puts the setup checklist and links above the long report (A-322)", () => {
    const css = read("src/styles/app.css").replace(/\/\*[\s\S]*?\*\//g, "");
    const block = /@media \(max-width: 900px\) \{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
    expect(block).toContain(".help-grid");
    expect(block).toMatch(/\.help-side\s*\{[^}]*order:\s*-1/);
  });
});
