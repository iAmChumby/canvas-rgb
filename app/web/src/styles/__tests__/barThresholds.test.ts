// The strip's thresholds follow one rank, lowest first (#586 item 3, R2, R9).
//
// The bug was that a single `@container strip (max-width: 1150px)` took four ranks at once: the
// now-playing detail (2), the status words (3), the power words (7) and the primary's label (8).
// Luke's point is that the fix is a stated order, not CSS tuning, so each rank has its own
// measured threshold and a row gives up one thing at a time.
//
// jsdom does no layout, so this reads the stylesheet's rules: where each rank's rule lives, and
// that the numbers fall in rank order. The widths themselves come from the probe in
// tools/bar-check.mjs (`.build/bar-check/widths.json`); the arithmetic is in the pull request.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

type Rule = { at: string; selectors: string[]; body: string };

const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/\/\*[\s\S]*?\*\//g, "");

function rules(text: string, at = ""): Rule[] {
  const out: Rule[] = [];
  let i = 0;
  while (i < text.length) {
    const open = text.indexOf("{", i);
    if (open === -1) break;
    let depth = 1;
    let j = open + 1;
    while (j < text.length && depth > 0) {
      if (text[j] === "{") depth += 1;
      else if (text[j] === "}") depth -= 1;
      j += 1;
    }
    const head = text.slice(i, open).replace(/^[\s\S]*;/, "").replace(/\s+/g, " ").trim();
    const body = text.slice(open + 1, j - 1);
    if (head.startsWith("@")) out.push(...rules(body, `${at} ${head}`.trim()));
    else out.push({ at, selectors: head.split(",").map((s) => s.trim()), body });
    i = j;
  }
  return out;
}

const all = rules(css);
const threshold = (r: Rule) => {
  const m = /@container strip \(max-width: (\d+)px\)/.exec(r.at);
  return m ? Number(m[1]) : null;
};
/** The threshold of the strip container rule that styles `selector`, if there is one. */
const at = (selector: string, predicate: (r: Rule) => boolean = () => true) => {
  const hit = all.find((r) => threshold(r) !== null && r.selectors.includes(selector) && predicate(r));
  return hit ? threshold(hit) : null;
};

describe("the strip gives way in rank order (#586 item 3)", () => {
  const detail = at(".strip-now-detail");
  const words = at(".strip-mark-text");
  const segments = at(".rd-actions .rd-profile-segments");
  const power = at(".strip-power-text");
  const primary = at(".rd-actions [data-bar-primary] .rd-btn-text", (r) => /font-size\s*:\s*0/.test(r.body));

  it("gives every rank its own threshold", () => {
    for (const [name, value] of Object.entries({ detail, words, segments, power, primary })) {
      expect({ name, found: value !== null }).toEqual({ name, found: true });
    }
    // The four ranks the old single 1150 rule took together are now four numbers.
    expect(new Set([detail, words, power, primary]).size).toBe(4);
  });

  it("steps down in rank order as the strip narrows", () => {
    // Rank 2 before 3 before 6 before 7 before 8.
    expect(detail).toBeGreaterThan(words!);
    expect(words).toBeGreaterThan(segments!);
    expect(segments).toBeGreaterThan(power!);
    expect(power).toBeGreaterThan(primary!);
  });

  it("never hides the page's own title, and never shrinks it", () => {
    for (const r of all) {
      if (r.selectors.some((s) => /\.rd-title h1$/.test(s))) {
        expect(r.body).not.toMatch(/display\s*:\s*none/);
      }
    }
    const base = all.find((r) => r.at === "" && r.selectors.includes(".rd-title h1"));
    expect(base?.body).toMatch(/flex:\s*none/);
  });
});
