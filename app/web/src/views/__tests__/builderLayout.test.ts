// Two layout faults of the stack builder. jsdom does no layout, so these read the stylesheets; the
// pixels were measured in a real browser (.build/screens/797/, gitignored, in the main checkout).

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (file: string) =>
  readFileSync(resolve(process.cwd(), file), "utf8").replace(/\r\n/g, "\n").replace(/\/\*[\s\S]*?\*\//g, "");
const app = read("src/styles/app.css");
const presets = read("src/styles/presets.css");

/** The body of the first rule whose selector list is exactly `selector`. */
const rule = (css: string, selector: string) =>
  [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].find((m) => m[1]!.trim().replace(/\s+/g, " ") === selector)?.[2] ?? "";

describe("a layer row's keys", () => {
  it("wrap as one group under the name, in a row that is never squashed", () => {
    // Eight things in a five-column grid put the move and hide keys on the next row's name.
    expect(rule(app, ".layer-row")).toContain("flex-wrap: wrap");
    expect(rule(app, ".layer-row")).toContain("flex: none");
    expect(rule(app, ".layer-keys")).toContain("margin-left: auto");
  });
});

describe("the Preset name field", () => {
  it("takes its width from the label that holds it", () => {
    // `width: 0` inside a column drew the field as its own padding, 26 px.
    expect(presets).not.toMatch(/\.preset-save \.name-field\s*[,{]/);
    expect(rule(app, ".preset-save .layer-field")).toContain("flex: 1 1 auto");
  });
});
