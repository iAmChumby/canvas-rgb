// Round 2 (L3c): the peripheral detail's number rows take the shared 96 px label column.
// The rule that actually governs them is the sections-scoped one — every settings row sits
// inside `.rd-peri-sections` — so that is the rule pinned here. The old
// `.peripheral-detail .prop-item[data-kind="number"]` rules are gone: they never won
// against it, and a fix landed on the losing rule once already.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/\/\*[\s\S]*?\*\//g, "");

describe("the peripheral number rows' label column (L3c round 2)", () => {
  it("the shared .prop-item column is 64 to 96 px", () => {
    expect(css).toMatch(
      /\.prop-item \{\n\s*display: grid;\n\s*grid-template-columns: minmax\(64px, 96px\) minmax\(0, 1fr\) 64px;/,
    );
  });

  it("the rule that governs number rows gives them that column and keeps the 48 px value column", () => {
    expect(css).toMatch(
      /\.rd-peripherals \.rd-peri-sections \.prop-item\[data-kind="number"\] \{\n\s*grid-template-columns: minmax\(64px, 96px\) minmax\(0, 1fr\) 48px;\n\}/,
    );
  });

  it("no second rule sets number-row columns under .peripheral-detail", () => {
    expect(css).not.toMatch(/\.peripheral-detail \.prop-item\[data-kind="number"\] \{/);
  });
});
