/**
 * The hero glow's motion math (issues #15 and #63).
 *
 * Pure functions and constants only: no DOM, no React, no framework. That is what lets the
 * site's regression tests run under the built-in Node test runner with no new dependency,
 * and it keeps the rule in one place for both the component and its tests.
 */

/** The most elapsed time one frame is allowed to ease over, in seconds. */
export const DT_MAX = 0.05;
/** The follow time constant, in seconds (a short ease, on time, not on frames). */
export const TAU_FOLLOW = 0.075;
/** The settle-back time constant, in seconds. */
export const TAU_SETTLE = 0.45;
/**
 * The furthest the light may travel in one 60 Hz frame, as a share of its own radius.
 * Kept as the familiar per-frame share; `MOVE_RATE` is the same limit expressed per second.
 */
export const MOVE_SHARE = 1 / 16;
/**
 * The move cap per second. The cap is scaled by the frame's elapsed time, so a long sweep
 * takes the same wall-clock time at 30, 60 and 144 Hz (issue #63) instead of taking longer
 * the lower the refresh rate.
 */
export const MOVE_RATE = 60 * MOVE_SHARE;

/** The share of the gap to the pointer a frame closes. */
export const easeK = (dt: number, tau: number): number => 1 - Math.exp(-dt / tau);

/**
 * The furthest the light may travel in one frame of length `dt`, in the same units as
 * `radius`. `dt` is the (capped) elapsed time, so the cap is a speed limit, not a per-frame
 * step: twice as many frames in a second each move half as far.
 */
export const moveCap = (radius: number, dt: number): number => radius * MOVE_RATE * dt;

/** A frame's elapsed time: the real gap since the previous frame, and the time it eases over. */
export type Elapsed = {
  /** The wall-clock time since the previous frame, in seconds. */
  gap: number;
  /** The time this frame eases over: the gap, capped at `DT_MAX`. */
  dt: number;
};

/** The motion's clock: it turns a frame's wall-clock reading into the time it may ease over. */
export type Clock = {
  /**
   * Reads one frame's wall clock (ms) and returns its elapsed time. The first frame after
   * the loop starts eases over one 60 Hz frame, so a loop that restarts does not jump.
   */
  at: (wall: number) => Elapsed;
};

/**
 * The light's clock (issue #611): elapsed time is read from the wall clock, never from the
 * frame's `requestAnimationFrame` timestamp.
 *
 * After a long task (a 500 ms stall) Chromium runs several catch-up frames in a burst: the
 * frames' timestamps are a normal frame apart, as if their 16.7 ms had passed, while only a
 * few milliseconds of wall time pass between them. A timestamp difference therefore hands
 * each frame of the burst a whole frame's worth of motion: measured, three frames moved the
 * pool 117 px in 16 ms of wall time, where the speed limit allows 70 px for one late frame
 * plus 22 px for the rest of that time. The speed limit is against wall time, so the burst
 * may move only what its own elapsed wall time allows.
 *
 * A frame with no wall time since the last one moves nothing, and its time is carried into
 * the next frame. `DT_MAX` still lets one genuinely late frame ease over the allowance that
 * #63 gives it, which is a single frame's worth and not a burst's.
 */
export const createClock = (): Clock => {
  let last: number | null = null;
  return {
    at(wall) {
      if (last === null) {
        last = wall;
        return { gap: 0, dt: 1 / 60 };
      }
      const gap = Math.max(0, (wall - last) / 1000);
      last = wall;
      return { gap, dt: Math.min(gap, DT_MAX) };
    },
  };
};
