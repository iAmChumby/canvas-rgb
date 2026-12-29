// The effect editor in the smallest window shows its Save and Close keys without scrolling the
// side pane: jsdom does no layout, so these rules are read from the stylesheet.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/\/\*[\s\S]*?\*\//g, "");

describe("the effect editor's side pane in the smallest window", () => {
  it("puts the title and its actions first and keeps the top of the pane in view", () => {
    expect(css).toMatch(
      /@container page \(max-width: 780px\)[\s\S]*?\.eff-edit-main\[data-code="true"\] \.eff-edit-side\s*\{[^}]*justify-content:\s*flex-start;/,
    );
    expect(css).toMatch(
      /\.eff-edit-main\[data-code="true"\] \.eff-edit-title\s*\{[^}]*order:\s*-1;/,
    );
  });

  it("caps the preview in the short, narrow window so the actions stay on screen", () => {
    expect(css).toMatch(
      /@container page \(max-height: 700px\) and \(max-width: 780px\)\s*\{[^}]*\.eff-edit-main\[data-code="true"\] \.eff-live\s*\{[^}]*max-width:\s*132px;/,
    );
  });
});
