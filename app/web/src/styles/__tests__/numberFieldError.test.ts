// The out-of-range line of a number in a property row spans the row: jsdom does no layout, so
// this reads the stylesheet rules that let it leave the number's narrow column.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/\/\*[\s\S]*?\*\//g, "");

describe("a number field's error line in a property row", () => {
  it("lets the wrapper take part in the row's grid and the error span every column", () => {
    expect(css).toMatch(/\.num-field-wrap\s*\{[^}]*display:\s*flex;[^}]*flex-direction:\s*column;/);
    expect(css).toMatch(
      /\.prop-item\[data-kind="number"\]\s+\.prop-control\s*>\s*\.num-field-wrap\s*\{[^}]*display:\s*contents;/,
    );
    expect(css).toMatch(
      /\.prop-item\[data-kind="number"\]\s+\.prop-control\s+\.error-line\s*\{[^}]*grid-column:\s*1\s*\/\s*-1;/,
    );
  });
});
