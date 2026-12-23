// The frame a thumbnail holds when it is not playing (#716). The first frame of a loop is often
// black or one flat colour (a fade in, a breath, a strobe), and a still tile like that reads as
// an empty one, so such a loop is stood for by its fullest frame.

import type { Thumb } from "@/lib/thumbs";

/**
 * "flat" is one color, "grey" is one color that is close to grey: the one that looks like a tile
 * with nothing in it.
 */
export type StillKind = "picture" | "flat" | "grey" | "dark";

export interface Still {
  frame: number;
  kind: StillKind;
}

/** What the tile says over a still that is hard to tell from no picture. */
export const STILL_WORDS: Record<StillKind, string | null> = { picture: null, flat: null, grey: "One color", dark: "Dark" };

/**
 * A pixel is lit from CIE L* 12, the daemon's own rule (`LIT_LIGHTNESS` and `lightness` in
 * `crates/canvas-daemon/src/thumbnail.rs`; `still.test.ts` runs the daemon test's cases). Here as
 * the linear luminance that lightness is.
 */
const LIT_LUMINANCE = ((12 + 16) / 116) ** 3;
/** One sRGB channel as linear light. */
const LINEAR = Array.from({ length: 256 }, (_, v) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4));
/** A frame with a smaller share of lit pixels than this reads as black. */
const LIT_SHARE = 0.03;
/** A frame whose channels all stay this close to each other reads as one color. */
const FLAT_SPREAD = 12;
/** One color whose channels differ by no more than this reads as grey (the empty tile's is 16). */
const GREY_CHROMA = 24;

function measure(data: Uint8Array, from: number, pixels: number): { kind: StillKind; lit: number; peak: number } {
  let lit = 0;
  let loR = 255, loG = 255, loB = 255;
  let hiR = 0, hiG = 0, hiB = 0;
  for (let i = from; i < from + pixels * 3; i += 3) {
    const r = data[i] ?? 0;
    const g = data[i + 1] ?? 0;
    const b = data[i + 2] ?? 0;
    if (0.2126 * LINEAR[r]! + 0.7152 * LINEAR[g]! + 0.0722 * LINEAR[b]! >= LIT_LUMINANCE) lit++;
    if (r < loR) loR = r;
    if (r > hiR) hiR = r;
    if (g < loG) loG = g;
    if (g > hiG) hiG = g;
    if (b < loB) loB = b;
    if (b > hiB) hiB = b;
  }
  const share = lit / pixels;
  const peak = Math.max(hiR, hiG, hiB);
  if (share < LIT_SHARE) return { kind: "dark", lit: share, peak };
  if (Math.max(hiR - loR, hiG - loG, hiB - loB) > FLAT_SPREAD) return { kind: "picture", lit: share, peak };
  const grey = Math.max(hiR, hiG, hiB) - Math.min(hiR, hiG, hiB) <= GREY_CHROMA;
  return { kind: grey ? "grey" : "flat", lit: share, peak };
}

const RANK: Record<StillKind, number> = { picture: 3, flat: 2, grey: 1, dark: 0 };

/** Each picture is measured once, however many components draw it. */
const stills = new WeakMap<Thumb, Still>();

function choose(thumb: Thumb): Still {
  const pixels = thumb.w * thumb.h;
  let best = { frame: 0, ...measure(thumb.data, 0, pixels) };
  if (best.kind === "picture") return { frame: 0, kind: "picture" };
  for (let frame = 1; frame < thumb.frames; frame++) {
    const next = { frame, ...measure(thumb.data, frame * pixels * 3, pixels) };
    const rank = RANK[next.kind] - RANK[best.kind];
    const oneColor = next.kind === "flat" || next.kind === "grey";
    const fuller = next.lit > best.lit || (oneColor && next.lit === best.lit && next.peak > best.peak);
    if (rank > 0 || (rank === 0 && fuller)) best = next;
  }
  return { frame: best.frame, kind: best.kind };
}

/**
 * The first frame when it shows a picture. Otherwise the best frame of the loop: a picture before
 * a color before grey before black, then the most lit; `kind` says what that frame still is.
 * One color lit everywhere in many frames is a breath, and stands at its brightest: the highest
 * channel, not luminance, so a loop that only changes hue keeps its first frame.
 */
export function stillFrame(thumb: Thumb): Still {
  let still = stills.get(thumb);
  if (!still) stills.set(thumb, (still = choose(thumb)));
  return still;
}
