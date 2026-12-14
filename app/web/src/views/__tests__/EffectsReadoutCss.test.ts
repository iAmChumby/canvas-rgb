import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

// The playing-scene readout and the preview caption (#741): what the screenshots showed wrong.
const css = readFileSync(join(__dirname, "..", "EffectsView.module.css"), "utf8");
const rule = (name: string) => css.match(new RegExp(`\\.${name}\\s*\\{([^}]*)\\}`))?.[1] ?? "";

describe("the effect panel's readout styles", () => {
  it("keeps tabular figures off the readout line, so '.' and ':' sit on their word", () => {
    expect(rule("appliedLine")).not.toMatch(/tabular-nums/);
  });

  it("keeps the live caption on one line beside the description", () => {
    expect(rule("liveNote")).toMatch(/white-space:\s*nowrap/);
    expect(rule("liveNote")).toMatch(/flex:\s*none/);
  });
});
