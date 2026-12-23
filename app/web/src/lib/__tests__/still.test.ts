// The frame a tile holds still must show something (#716): a loop that opens on black or one flat
// colour is stood for by a fuller frame, and one with nothing better says what it is.

import { describe, expect, it } from "vitest";
import { stillFrame } from "@/lib/still";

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
  it("says so when the whole loop is dark", () => {
    expect(stillFrame(loop(black, black))).toEqual({ frame: 0, kind: "dark" });
  });
});
