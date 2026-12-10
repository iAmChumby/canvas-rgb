// Regression tests for the hero glow's motion math (issues #15, #63 and #611).
// Node's built-in runner: no test framework, no new dependency. Node 22 imports the pure
// ./src/components/glow.ts module directly (type stripping), so the test reads the same code
// the component runs.
import test from "node:test";
import assert from "node:assert/strict";
import {
  DT_MAX,
  MOVE_RATE,
  MOVE_SHARE,
  TAU_FOLLOW,
  createClock,
  easeK,
  moveCap,
} from "../src/components/glow.ts";

/** How long it takes a cap-limited light to cross `distance`, simulated at a given refresh rate. */
function sweepSeconds(distance, hz) {
  const dt = 1 / hz;
  let travelled = 0;
  let seconds = 0;
  // Enough frames to cross even at the lowest rate, with a wall-clock stop.
  for (let i = 0; i < hz * 5 && travelled < distance; i++) {
    travelled += moveCap(distance, dt);
    seconds += dt;
  }
  return travelled >= distance ? seconds : Infinity;
}

test("the follow ease closes the same share of the gap in the same time", () => {
  // The ease is exponential in elapsed time, so two 120 Hz frames (the same wall-clock time
  // as one 60 Hz frame) close exactly the same share: the input is time, not a frame count.
  const k60 = easeK(1 / 60, TAU_FOLLOW);
  const k120 = easeK(1 / 120, TAU_FOLLOW);
  assert.ok(Math.abs(k60 - (1 - (1 - k120) ** 2)) < 1e-9);
  // After three time constants about 95% of the gap is closed, at any refresh rate.
  assert.ok(Math.abs(easeK(3 * TAU_FOLLOW, TAU_FOLLOW) - 0.9502) < 0.001);
  assert.ok(DT_MAX > 0 && DT_MAX < 0.1);
});

test("the move cap is a speed, not a per-frame step (issue #63)", () => {
  const radius = 200;
  // At 60 Hz the new cap is exactly the old per-frame share, so the familiar feel is kept.
  assert.ok(Math.abs(moveCap(radius, 1 / 60) - radius * MOVE_SHARE) < 1e-9);
  assert.ok(Math.abs(MOVE_RATE - 60 * MOVE_SHARE) < 1e-9);
  // Twice the frames in a second each move half as far.
  assert.ok(Math.abs(moveCap(radius, 1 / 144) * 144 - moveCap(radius, 1 / 60) * 60) < 1e-6);
  assert.ok(Math.abs(moveCap(radius, 1 / 30) * 30 - moveCap(radius, 1 / 60) * 60) < 1e-6);
});

test("a long sweep takes the same wall-clock time at 30, 60 and 144 Hz (issue #63)", () => {
  const distance = 600; // the sweep the review measured
  const t30 = sweepSeconds(distance, 30);
  const t60 = sweepSeconds(distance, 60);
  const t144 = sweepSeconds(distance, 144);
  // The old per-frame cap took ~0.5 s at 144 Hz, ~0.7 s at 60 Hz, ~1.1 s at 30 Hz.
  assert.ok(Math.abs(t30 - t60) < 0.02, `30 Hz ${t30}s vs 60 Hz ${t60}s`);
  assert.ok(Math.abs(t60 - t144) < 0.02, `60 Hz ${t60}s vs 144 Hz ${t144}s`);
});

/**
 * The moves a cap-limited light makes, replayed through the motion clock.
 *
 * `frames` are [stamp, wall] pairs, in ms: the stamp is what requestAnimationFrame passes
 * the frame callback, and wall is performance.now() read inside the same callback. They are
 * the same number on an ordinary frame. After a long task the browser runs catch-up frames
 * whose stamps are a nominal frame apart while almost no wall time passes between them
 * (issue #611), and that is the pair the clock has to tell apart: the stamp is recorded here
 * only so the replay is the measured sequence, and the clock must never read it. The pointer
 * is far away in this replay, so every frame is cap-limited and the move is exactly moveCap.
 */
function movesThrough(frames, radius) {
  const clock = createClock();
  return frames.map(([, wall]) => moveCap(radius, clock.at(wall).dt));
}

/** The time to cross `distance` at `hz`, with the wall clock and the clock the loop uses. */
function sweepThroughClock(distance, hz) {
  const clock = createClock();
  const step = 1000 / hz;
  let wall = clock.at(0).dt * 1000; // the first frame eases over one 60 Hz frame
  let travelled = 0;
  let seconds = 0;
  for (let i = 0; i < hz * 5 && travelled < distance; i++) {
    wall += step;
    const { dt } = clock.at(wall);
    travelled += moveCap(distance, dt);
    seconds += dt;
  }
  return travelled >= distance ? seconds : Infinity;
}

test("a stalled burst moves at most one DT_MAX frame plus its own wall time (#611)", () => {
  // 1440x900, dark, the width the issue measured: the field's smaller side times 0.42.
  const radius = 373.4;
  const hz = 1000 / 60;
  const nominal = moveCap(radius, 1 / 60); // 23.3 px: the 60 Hz figure the issue quotes
  const frames = [];
  let stamp = 0;
  let wall = 0;
  // A steady 60 Hz sweep up to the stall.
  for (let i = 0; i < 12; i++) {
    stamp = i * hz;
    wall = i * hz;
    frames.push([stamp, wall]);
  }
  const before = frames.length - 1;
  // The stall: 500 ms of wall clock with no frame, then the browser's catch-up frames. Their
  // stamps carry on a nominal frame apart (which is what the measurement showed: each queued
  // frame is stamped as if its 16.7 ms had passed), while only a few ms of wall time do.
  stamp += hz;
  wall += 500;
  const after = frames.length;
  frames.push([stamp, wall]);
  const burstMs = 24;
  for (let i = 0; i < 5; i++) {
    stamp += hz;
    wall += burstMs / 5;
    frames.push([stamp, wall]);
  }
  const moves = movesThrough(frames, radius);
  const burst = moves.slice(after);
  const burstMove = burst.reduce((a, b) => a + b, 0);
  // The bar: the first frame after the stall may ease over the DT_MAX allowance that #63
  // gives one late frame, and the burst after it may move only what its own wall time
  // allows. Nothing may move twice the same wall time.
  const bound = moveCap(radius, DT_MAX) + moveCap(radius, burstMs / 1000);
  assert.ok(
    burstMove <= bound + 1e-9,
    `the burst moved ${burstMove.toFixed(1)} px in ${burstMs} ms, over the ${bound.toFixed(1)} px bound`,
  );
  // Each frame is inside the allowance, and only the first may use all of it.
  for (const [i, d] of burst.entries()) {
    assert.ok(d <= moveCap(radius, DT_MAX) + 1e-9, `burst frame ${i} moved ${d.toFixed(1)} px`);
  }
  for (const d of burst.slice(1)) {
    assert.ok(d <= moveCap(radius, burstMs / 1000 / 5) + 1e-9, `a catch-up frame moved ${d.toFixed(1)} px`);
  }
  assert.ok(burst[0] > nominal, "the first frame after the stall should use the late-frame allowance");
  // The sweep before the stall is unchanged: a normal frame still moves a normal frame's worth.
  for (const d of moves.slice(1, before)) assert.ok(Math.abs(d - nominal) < 1e-9);
});

test("the wall clock keeps the 30 and 60 Hz sweep times equal (#63, #611)", () => {
  const distance = 600;
  const t30 = sweepThroughClock(distance, 30);
  const t60 = sweepThroughClock(distance, 60);
  const t144 = sweepThroughClock(distance, 144);
  assert.ok(Number.isFinite(t30) && Number.isFinite(t60) && Number.isFinite(t144), "a sweep did not finish");
  assert.ok(Math.abs(t30 - t60) < 0.02, `30 Hz ${t30}s vs 60 Hz ${t60}s`);
  assert.ok(Math.abs(t60 - t144) < 0.02, `60 Hz ${t60}s vs 144 Hz ${t144}s`);
  // Two frames with no wall time between them move nothing, and their time is carried: the
  // light never moves twice for the same wall clock.
  const clock = createClock();
  assert.ok(clock.at(1000).dt > 0);
  assert.equal(clock.at(1000).dt, 0);
  assert.equal(clock.at(1000).gap, 0);
  assert.ok(Math.abs(clock.at(1010).gap - 0.01) < 1e-9);
});
