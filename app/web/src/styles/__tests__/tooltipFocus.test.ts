// A tooltip shows on hover and on keyboard focus, never on the focus a pointer press gives: a
// sheet that opens from a click focuses its Close key, and that must not pop a bubble by itself.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/\/\*[\s\S]*?\*\//g, "");

describe("the shared Tooltip's focus rule", () => {
  it("shows on keyboard focus-visible, not on any focus the pointer gave", () => {
    expect(css).toMatch(/\.tip:hover \.tip-bubble,\s*\.tip:has\(:focus-visible\) \.tip-bubble\s*\{[^}]*opacity:\s*1;/);
    expect(css).not.toMatch(/\.tip:focus-within \.tip-bubble/);
  });
});
