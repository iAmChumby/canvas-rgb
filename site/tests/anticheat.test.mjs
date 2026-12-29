// Anticheat check list (#1106):
//   - Validates entry fields, YYYY-MM-DD dates (no malformed or future dates), and unique game names;
//   - Verifies site/content/anticheat.json is valid and each result says up to which day it holds;
//   - Checks that the home page and footer links depend on the list having an entry;
//   - Checks that the built page shows every game with its date, and that the home page links to it.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const repo = path.resolve(site, "..");
const read = (base, rel) => fs.readFileSync(path.join(base, rel), "utf8");

const TODAY = "2026-12-27";
const SAMPLE_ENTRY = {
  game: "Sample Game",
  anticheat: "Sample AC",
  checked: "2026-12-20",
  canvas: "0.25.1",
  pawnio: "2.0.0",
  openrgb: "0.9",
  running: ["lighting", "fans", "screen effect", "audio effect"],
  result: "no warning, kick or ban seen",
};

test("anticheat validator accepts a complete entry and rejects missing fields, bad/future dates, and duplicates (#1106)", async () => {
  const { validateAnticheatEntries } = await import("../src/lib/anticheat.mjs");

  const valid = validateAnticheatEntries([SAMPLE_ENTRY], { today: TODAY });
  assert.equal(valid.length, 1);
  assert.equal(valid[0].game, "Sample Game");

  for (const field of ["game", "anticheat", "checked", "canvas", "pawnio", "openrgb", "running", "result"]) {
    const missing = { ...SAMPLE_ENTRY };
    delete missing[field];
    assert.throws(() => validateAnticheatEntries([missing], { today: TODAY }), new RegExp(field));
  }

  for (const badDate of ["2026-1-5", "2026-13-01", "2026-02-30", "2026/12/20", "yesterday", ""]) {
    assert.throws(
      () => validateAnticheatEntries([{ ...SAMPLE_ENTRY, checked: badDate }], { today: TODAY }),
      /checked|date/i,
      `expected malformed date ${JSON.stringify(badDate)} to fail`,
    );
  }

  assert.throws(
    () => validateAnticheatEntries([{ ...SAMPLE_ENTRY, checked: "2026-12-28" }], { today: TODAY }),
    /future/i,
  );

  assert.throws(
    () => validateAnticheatEntries([{ ...SAMPLE_ENTRY, running: [] }], { today: TODAY }),
    /running/i,
  );

  assert.throws(
    () =>
      validateAnticheatEntries(
        [SAMPLE_ENTRY, { ...SAMPLE_ENTRY, game: "sample game" }],
        { today: TODAY },
      ),
    /duplicate/i,
  );
});

test("row formatter produces one row per entry and empty list shows no links (#1106)", async () => {
  const { formatAnticheatRows, hasAnticheatEntries } = await import("../src/lib/anticheat.mjs");

  assert.equal(hasAnticheatEntries([]), false);
  assert.equal(hasAnticheatEntries([SAMPLE_ENTRY]), true);

  assert.deepEqual(formatAnticheatRows([]), []);
  const two = [
    SAMPLE_ENTRY,
    { ...SAMPLE_ENTRY, game: "Second Sample", checked: "2026-12-19", running: ["lighting", "fans"] },
  ];
  const rows = formatAnticheatRows(two);
  assert.equal(rows.length, 2);
  assert.equal(rows[0].game, "Sample Game");
  assert.equal(rows[0].running, "lighting, fans, screen effect, audio effect");
  assert.equal(rows[1].game, "Second Sample");
  assert.equal(rows[1].running, "lighting, fans");
});

test("site/content/anticheat.json validates cleanly and every result says up to which day (#1106)", async () => {
  const dataPath = path.join(site, "content", "anticheat.json");
  assert.ok(fs.existsSync(dataPath), "site/content/anticheat.json is missing");
  const data = JSON.parse(fs.readFileSync(dataPath, "utf8"));
  const { validateAnticheatEntries } = await import("../src/lib/anticheat.mjs");
  const validated = validateAnticheatEntries(data, { today: TODAY });
  assert.ok(validated.length > 0, "the list holds at least one game");
  for (const entry of validated) {
    assert.match(entry.result, /^No warning, kick or ban as of \d{4}-\d{2}-\d{2}$/, entry.game);
  }
});

test("Install and Footer only show the anticheat link when entries exist (#1106)", () => {
  for (const rel of ["src/components/Install.tsx", "src/components/Footer.tsx"]) {
    const src = read(site, rel);
    assert.match(src, /hasAnticheatEntries/, `${rel} must gate the anticheat link on hasAnticheatEntries`);
    assert.match(src, /\{SHOW_ANTICHEAT && \(/, `${rel} must conditionally render the anticheat link`);
    assert.match(src, /\/anticheat/, `${rel} must link to /anticheat when populated`);
  }
});

test("docs explain how to add a checked game (#1106)", () => {
  const releasing = read(repo, "docs/releasing.md");
  assert.match(releasing, /site\/content\/anticheat\.json/);
  assert.match(releasing, /up to which day/);
  assert.match(releasing, /canvas-rgb about/);
});

test("built anticheat page lists every game and the home page links to it (#1106)", () => {
  const built = (rel) => {
    const file = path.join(site, "out", rel);
    assert.ok(fs.existsSync(file), `site/out/${rel} is missing; build the site first`);
    return fs
      .readFileSync(file, "utf8")
      .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "")
      .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, "");
  };
  const page = built(path.join("anticheat", "index.html"));
  assert.match(page, /Games checked for anticheat trouble/);
  assert.match(page, /not listed was not checked\./);
  assert.doesNotMatch(page, /No game has been checked yet\./);
  for (const entry of JSON.parse(fs.readFileSync(path.join(site, "content", "anticheat.json"), "utf8"))) {
    assert.ok(page.includes(entry.game) && page.includes(entry.checked), `${entry.game} is on the page`);
  }
  assert.match(built("index.html"), /href="[^"]*\/anticheat/i, "the home page links to the list");
});
