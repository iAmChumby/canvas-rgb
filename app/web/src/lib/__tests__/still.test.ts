// The frame a tile holds still must show something (#716): a loop that opens on black or one flat
// colour is stood for by a fuller frame, and one with nothing better says what it is.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { STILL_WORDS, stillFrame } from "@/lib/still";

type Fill = (pixel: number) => [number, number, number];
const black: Fill = () => [0, 0, 0];
const red: Fill = () => [200, 0, 0];
const bars: Fill = (p) => (p % 2 ? [220, 220, 220] : [0, 0, 120]);

function loop(...frames: Fill[]) {
  const w = 8;
  const h = 4;
  const data = new Uint8Array(frames.flatMap((f) => Array.from({ length: w * h }, (_, p) => f(p)).flat()));
  return { w, h, frames: frames.length, data };
}

describe("stillFrame", () => {
  it("keeps the first frame when it shows a picture", () => {
    expect(stillFrame(loop(bars, red))).toEqual({ frame: 0, kind: "picture" });
  });
  it("passes over a black or one-colour first frame for a fuller one", () => {
    expect(stillFrame(loop(black, red, bars))).toEqual({ frame: 2, kind: "picture" });
    expect(stillFrame(loop(black, red))).toEqual({ frame: 1, kind: "flat" });
  });
  it("holds a breath of one color at its brightest frame, not its first lit one", () => {
    const violet = (v: number): Fill => () => [Math.round(v * 0.38), 0, v];
    expect(stillFrame(loop(violet(128), violet(64), violet(248), violet(200)))).toEqual({ frame: 2, kind: "flat" });
  });
  it("keeps the first lit frame of a loop that only changes hue", () => {
    const cyan: Fill = () => [0, 192, 248];
    const yellow: Fill = () => [248, 248, 0];
    expect(stillFrame(loop(cyan, yellow))).toEqual({ frame: 0, kind: "flat" });
  });
  it("shows an effect that peaks at grey 32, the dimmest lit grey, and does not call it dark", () => {
    const grey = (v: number): Fill => () => [v, v, v];
    expect(stillFrame(loop(grey(0), grey(16), grey(32), grey(31)))).toEqual({ frame: 2, kind: "grey" });
  });
  it("says so when the whole loop is dark", () => {
    expect(stillFrame(loop(black, black))).toEqual({ frame: 0, kind: "dark" });
  });
  it("counts a pure blue as lit, and lets it stand for a loop over a dim red", () => {
    const blue: Fill = () => [0, 0, 255];
    const dimRed: Fill = () => [70, 0, 0];
    expect(stillFrame(loop(blue))).toEqual({ frame: 0, kind: "flat" });
    expect(stillFrame(loop(black, dimRed, blue))).toEqual({ frame: 2, kind: "flat" });
  });
  it("words only a one-color picture that is near grey", () => {
    const word = (rgb: [number, number, number]) => STILL_WORDS[stillFrame(loop(() => rgb)).kind];
    for (const rgb of [[255, 255, 255], [128, 128, 128], [168, 174, 184]] as const) expect(word([...rgb])).toBe("One color");
    // Solid violet, the warm White default and a cyan are plainly pictures.
    for (const rgb of [[96, 0, 252], [248, 208, 168], [0, 192, 248]] as const) expect(word([...rgb])).toBeNull();
    expect(word([16, 16, 16])).toBe("Dark");
  });
});

describe("the lit rule is the daemon's", () => {
  // Read from the daemon's own test, so a change to its rule fails here until this one follows.
  const rust = readFileSync(resolve(process.cwd(), "../../crates/canvas-daemon/src/thumbnail.rs"), "utf8");
  const cases = [...rust.matchAll(/score_of_a_flat_colour\(\[(\d+), (\d+), (\d+)\]\)(?:\.lit_avg)?, ([01])\.0/g)];

  it("uses the daemon's lightness bar", () => {
    expect(rust).toContain("pub const LIT_LIGHTNESS: f64 = 12.0;");
    // Its sixth, [16, 16, 16], is written through a variable and is the "Dark" case above.
    expect(cases.length).toBeGreaterThanOrEqual(5);
  });
  it.each(cases.map((m) => [`${m[1]},${m[2]},${m[3]}`, m[4] === "1"] as const))("%s lit: %s", (rgb, lit) => {
    const color = rgb.split(",").map(Number) as [number, number, number];
    expect(stillFrame(loop(() => color)).kind !== "dark").toBe(lit);
  });
});
