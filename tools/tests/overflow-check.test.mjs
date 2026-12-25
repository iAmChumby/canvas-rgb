// Regression test for #954 (A-319): overflow-check must fail when any portal cannot be matched
// to its opening control (unknownTotal > 0), when 0 checks ran, or when any hit was reported.
// verdict() is exported from the tool so these run without a browser. Run with:
//   node --test tools/tests/overflow-check.test.mjs

import test from "node:test";
import assert from "node:assert/strict";
import { verdict } from "../overflow-check.mjs";

test("a run with measured checks, no hits, and no unknown portals passes", () => {
  assert.deepEqual(verdict({ checks: 10, failures: 0, unknownTotal: 0 }), []);
});

test("a run with zero checks fails", () => {
  const reasons = verdict({ checks: 0, failures: 0, unknownTotal: 0 });
  assert.equal(reasons.length, 1);
  assert.match(reasons[0], /0 view checks/);
});

test("a run with hits fails", () => {
  const reasons = verdict({ checks: 10, failures: 2, unknownTotal: 0 });
  assert.equal(reasons.length, 1);
  assert.match(reasons[0], /2 hit/);
});

test("a run with unmeasured (unknown) portals fails even when hits is 0", () => {
  const reasons = verdict({ checks: 10, failures: 0, unknownTotal: 2 });
  assert.equal(reasons.length, 1);
  assert.match(reasons[0], /2 unknown portal/);
});
