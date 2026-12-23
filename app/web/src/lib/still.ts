// The frame a thumbnail holds when it is not playing (#716). The first frame of a loop is often
// black or one flat colour (a fade in, a breath, a strobe), and a still tile like that reads as
// an empty one, so such a loop is stood for by its fullest frame.

import type { Thumb } from "@/lib/thumbs";

export type StillKind = "picture" | "dark" | "flat";

/** What the tile says over a still that is hard to tell from no picture. */
export const STILL_WORDS: Record<StillKind, string | null> = { picture: null, dark: "Dark", flat: "One colour" };

/** A pixel counts as lit from this luma (of 255); the daemon's tile bar draws the line near it. */
const LIT_LUMA = 32;
/** A frame with a smaller share of lit pixels than this reads as black. */
const LIT_SHARE = 0.03;
/** A frame whose channels all stay this close to each other reads as one colour. */
const FLAT_SPREAD = 12;

function measure(data: Uint8Array, from: number, pixels: number): { kind: StillKind; lit: number } {
  let lit = 0;
  const lo = [255, 255, 255];
  const hi = [0, 0, 0];
  for (let i = from; i < from + pixels * 3; i += 3) {
    const r = data[i] ?? 0;
    const g = data[i + 1] ?? 0;
    const b = data[i + 2] ?? 0;
    if (0.2126 * r + 0.7152 * g + 0.0722 * b >= LIT_LUMA) lit++;
    [r, g, b].forEach((v, c) => {
      if (v < lo[c]!) lo[c] = v;
      if (v > hi[c]!) hi[c] = v;
    });
  }
  const share = lit / pixels;
  const flat = hi.every((v, c) => v - lo[c]! <= FLAT_SPREAD);
  return { kind: share < LIT_SHARE ? "dark" : flat ? "flat" : "picture", lit: share };
}

const RANK: Record<StillKind, number> = { picture: 2, flat: 1, dark: 0 };

/**
 * The first frame when it shows a picture. Otherwise the best frame of the loop: a picture before
 * one colour before black, then the most lit; `kind` says what that frame still is.
 */
export function stillFrame(thumb: Thumb): { frame: number; kind: StillKind } {
  const pixels = thumb.w * thumb.h;
  let best = { frame: 0, ...measure(thumb.data, 0, pixels) };
  if (best.kind === "picture") return { frame: 0, kind: "picture" };
  for (let frame = 1; frame < thumb.frames; frame++) {
    const next = { frame, ...measure(thumb.data, frame * pixels * 3, pixels) };
    const rank = RANK[next.kind] - RANK[best.kind];
    if (rank > 0 || (rank === 0 && next.lit > best.lit)) best = next;
  }
  return { frame: best.frame, kind: best.kind };
}
