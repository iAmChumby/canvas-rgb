// Regression tests for #954 (A-241, A-326): capture-react must reject empty or unknown
// view/viewport selections (naming what was not found and what exists), and must detect
// missing screenshots against the requested matrix. Run with:
//   node --test tools/tests/capture-react.test.mjs

import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  ALL_VIEWS,
  ALL_VIEWPORTS,
  THEMES,
  pick,
  expectedShots,
  findMissingShots,
} from "../ui-capture/capture-react.mjs";

const script = fileURLToPath(new URL("../ui-capture/capture-react.mjs", import.meta.url));
const viewKey = (v) => v.name;
const vpKey = (v) => `${v.w}x${v.h}`;

test("pick returns the full list only when the env var is unset", () => {
  assert.equal(pick(undefined, ALL_VIEWS, viewKey, "UI_CAPTURE_VIEWS"), ALL_VIEWS);
  assert.equal(pick(null, ALL_VIEWPORTS, vpKey, "UI_CAPTURE_VIEWPORTS"), ALL_VIEWPORTS);
});

test("pick rejects empty strings, whitespace, commas, and empty JSON arrays", () => {
  for (const raw of ["", "   ", " , , ", "[]"]) {
    assert.throws(
      () => pick(raw, ALL_VIEWS, viewKey, "UI_CAPTURE_VIEWS"),
      (err) => {
        assert.match(err.message, /UI_CAPTURE_VIEWS/);
        assert.match(err.message, /empty/i);
        assert.match(err.message, /scenes/);
        return true;
      },
      `expected empty error for ${JSON.stringify(raw)}`,
    );
  }
});

test("pick rejects unknown view or viewport names and lists what exists", () => {
  assert.throws(
    () => pick("nonexistent", ALL_VIEWS, viewKey, "UI_CAPTURE_VIEWS"),
    (err) => {
      assert.match(err.message, /UI_CAPTURE_VIEWS/);
      assert.match(err.message, /nonexistent/);
      assert.match(err.message, /scenes/);
      return true;
    },
  );
  assert.throws(
    () => pick("scenes,typo-view", ALL_VIEWS, viewKey, "UI_CAPTURE_VIEWS"),
    (err) => {
      assert.match(err.message, /typo-view/);
      assert.match(err.message, /effects/);
      return true;
    },
  );
  assert.throws(
    () => pick("9999x1", ALL_VIEWPORTS, vpKey, "UI_CAPTURE_VIEWPORTS"),
    (err) => {
      assert.match(err.message, /UI_CAPTURE_VIEWPORTS/);
      assert.match(err.message, /9999x1/);
      assert.match(err.message, /1440x900/);
      return true;
    },
  );
});

test("pick returns matching items and accepts non-empty JSON arrays", () => {
  assert.deepEqual(
    pick("scenes,help", ALL_VIEWS, viewKey, "UI_CAPTURE_VIEWS").map(viewKey),
    ["scenes", "help"],
  );
  assert.deepEqual(
    pick('[{"name":"custom","path":"/custom/"}]', ALL_VIEWS, viewKey, "UI_CAPTURE_VIEWS"),
    [{ name: "custom", path: "/custom/" }],
  );
  assert.deepEqual(
    pick("1440x900,900x600", ALL_VIEWPORTS, vpKey, "UI_CAPTURE_VIEWPORTS"),
    [{ w: 1440, h: 900 }, { w: 900, h: 600 }],
  );
});

test("findMissingShots lists every requested screenshot that was not saved", () => {
  const views = [{ name: "scenes", path: "/" }, { name: "fans", path: "/fans/" }];
  const viewports = [{ w: 1440, h: 900 }];
  const expected = expectedShots(views, viewports, THEMES, "#section", undefined);
  assert.equal(expected.length, 4);
  const missing = findMissingShots(expected, [
    "scenes-scrolled-react-1440x900-dark.png",
    "fans-scrolled-react-1440x900-light.png",
  ]);
  assert.deepEqual(missing, [
    "fans-scrolled-react-1440x900-dark.png",
    "scenes-scrolled-react-1440x900-light.png",
  ]);
  assert.deepEqual(findMissingShots(expected, expected.map((s) => s.file)), []);
});

test("CLI exits non-zero before launching a browser when UI_CAPTURE_VIEWS names nothing", () => {
  const res = spawnSync(process.execPath, [script], {
    cwd: path.resolve(path.dirname(script), "../.."),
    env: { ...process.env, UI_CAPTURE_VIEWS: "nonexistent" },
    encoding: "utf8",
  });
  assert.notEqual(res.status, 0);
  assert.match(res.stderr, /UI_CAPTURE_VIEWS/);
  assert.match(res.stderr, /nonexistent/);
  assert.match(res.stderr, /scenes/);
});
