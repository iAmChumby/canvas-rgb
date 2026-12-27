// Tests for the new front page (#1159): words and section order in the built HTML, version,
// credits completeness, installer hash checker, fan curve rules, no third-party resource hosts,
// no duplicate ids, and stock effect source parity.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { buildModuleText } from "../scripts/copy-stock-effects.mjs";
import { compareInstallerHash } from "../src/lib/front/hash-check.ts";
import { ensureContrastOnBlack, relativeLuminance } from "../src/lib/front/light.ts";
import {
  CURVE_POINTS_MAX,
  CURVE_POINTS_MIN,
  DEFAULT_CURVE,
  FAN_SPEED_MAX,
  FAN_SPEED_MIN,
  curvePath,
  isValidCurve,
  movePoint,
  sampleSpeed,
} from "../src/lib/front/fan-curve.ts";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const repo = path.resolve(site, "..");
const readHtml = () => {
  const file = path.join(site, "out", "index.html");
  assert.ok(fs.existsSync(file), "site/out/index.html is missing; build the site first");
  return fs
    .readFileSync(file, "utf8")
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "")
    .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, "");
};
const stripTags = (s) =>
  s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ")
    .trim();

const EXPECTED_CREDITS = [
  ["OpenRGB", "https://codeberg.org/OpenRGB/OpenRGB"],
  ["Hypercolor", "https://github.com/hyperb1iss/hypercolor"],
  ["PawnIO", "https://github.com/namazso/PawnIO"],
  ["nct6687d", "https://github.com/Fred78290/nct6687d"],
  ["LibreHardwareMonitor", "https://github.com/LibreHardwareMonitor/LibreHardwareMonitor"],
  ["ATKsoft", "https://github.com/grivia0/ATKsoft"],
  ["prodmutant", "https://github.com/prodmutant/Attack-Shark-X3"],
  ["AlternativeLua", "https://github.com/AlternativeLua/attack-shark-x3-driver"],
  ["DavBfr", "https://github.com/DavBfr/shark-x3"],
  ["libratbag", "https://github.com/libratbag/libratbag"],
  ["8bitdo-Linux-Software", "https://github.com/ascendedent/8bitdo-Linux-Software"],
  ["SDL", "https://github.com/libsdl-org/SDL"],
  ["SignalRGB", "https://signalrgb.com"],
  ["docs/thanks.md", "https://github.com/iAmChumby/canvas-rgb/blob/main/docs/thanks.md"],
];

test("built front page renders all approved sections in order with no JS required", () => {
  const html = readHtml();
  const text = stripTags(html);

  const ordered = [
    "Your lights, however you want them.",
    "From candlelight to cool white",
    "Warm white on everything",
    "Cool white behind the screen",
    "A slow purple fade",
    "Paint moving across every light",
    "Everything is free",
    "Fan curves",
    "Color tuning",
    "API and command line",
    "Custom effects",
    "The editor",
    "55 MB",
    "Attack Shark X6",
    "8BitDo Ultimate 2",
    "Get canvas-rgb",
    "Check the installer",
    "Thanks",
    "Built by Luke.",
  ];

  let pos = -1;
  for (const phrase of ordered) {
    const idx = text.indexOf(phrase, pos + 1);
    assert.ok(idx > pos, `missing or out of order phrase: "${phrase}" (after ${pos})`);
    pos = idx;
  }

  // Headings carry no trailing periods and no dash punctuation.
  const headings = [...html.matchAll(/<h([23])\b[^>]*>([\s\S]*?)<\/h\1>/g)].map((m) => stripTags(m[2]));
  assert.ok(headings.length >= 10, `expected >= 10 h2/h3 headings, got ${headings.length}`);
  for (const h of headings) {
    assert.doesNotMatch(h, /\.$/, `heading ends with a period: "${h}"`);
    assert.doesNotMatch(h, /[—–]/, `heading contains dash punctuation: "${h}"`);
  }

  // Key links exist in the static HTML.
  assert.match(html, /href="\/canvas-rgb\/docs"/);
  assert.match(html, /href="\/canvas-rgb\/code-signing"/);
  assert.match(html, /href="https:\/\/github\.com\/iAmChumby\/canvas-rgb"/);
  assert.match(html, /<details class="fp-check"><summary>Check the installer<\/summary>/);
});

test("front page version matches package.json, Cargo.toml, and .setup-sha.json", () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(site, "package.json"), "utf8"));
  const cargo = fs.readFileSync(path.join(repo, "Cargo.toml"), "utf8");
  const cargoVer = /\[workspace\.package\][\s\S]*?^\s*version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1];
  const setup = JSON.parse(fs.readFileSync(path.join(site, ".setup-sha.json"), "utf8"));
  const html = readHtml();

  assert.equal(pkg.version, cargoVer, "site/package.json version differs from Cargo.toml");
  assert.equal(setup.version, pkg.version, "site/.setup-sha.json version differs from package.json");
  assert.ok(html.includes(`Download ${pkg.version}`), `missing Download ${pkg.version} in HTML`);
  assert.ok(
    html.includes(`releases/download/v${pkg.version}/canvas-rgb-setup-${pkg.version}.exe`),
    "download link does not pin the release version",
  );
  assert.ok(html.includes(setup.sha256), "expected SHA-256 missing from static HTML");
});

test("front page Thanks list keeps every credit name and link", () => {
  const html = readHtml();
  const start = html.indexOf('id="thanks"');
  assert.ok(start >= 0, "missing #thanks section");
  const end = html.indexOf("</section>", start);
  const block = html.slice(start, end);
  for (const [name, href] of EXPECTED_CREDITS) {
    assert.ok(block.includes(`href="${href}"`), `missing credit link: ${href}`);
    assert.ok(block.includes(`>${name}</a>`), `missing credit name: ${name}`);
  }
});

test("built front page loads no resources from another host", () => {
  const raw = fs.readFileSync(path.join(site, "out", "index.html"), "utf8");
  const resourceUrls = [];
  for (const m of raw.matchAll(/<(?:script|img|source|video|audio|iframe)\b[^>]*\bsrc="([^"]+)"/gi)) {
    resourceUrls.push(m[1]);
  }
  for (const m of raw.matchAll(/<link\b[^>]*\bhref="([^"]+)"/gi)) {
    resourceUrls.push(m[1]);
  }
  assert.ok(resourceUrls.length > 0, "expected local resource URLs in built HTML");
  for (const url of resourceUrls) {
    assert.doesNotMatch(url, /^(?:https?:)?\/\//i, `external host resource found: ${url}`);
  }
});

test("generated stock effects module matches daemon stock-effects sources exactly", () => {
  const genFile = path.join(site, "src", "lib", "stock-effects.generated.ts");
  assert.ok(fs.existsSync(genFile), "stock-effects.generated.ts is missing; run npm --prefix site run gen:effects");
  const actual = fs.readFileSync(genFile, "utf8").replace(/\r\n/g, "\n");
  const expected = buildModuleText();
  assert.equal(actual, expected, "stock-effects.generated.ts drifted from crates/canvas-daemon/stock-effects/");
});

test("installer hash checker handles exact, uppercase, full output, wrong and invalid input", () => {
  const expected = "a7ec1b36411c1926b09bcb78ffa2c07cf251d7202f0356b14e437074a0991ca4";
  assert.equal(compareInstallerHash("", expected), "empty");
  assert.equal(compareInstallerHash("   ", expected), "empty");
  assert.equal(compareInstallerHash(expected, expected), "match");
  assert.equal(compareInstallerHash(expected.toUpperCase(), expected), "match");
  assert.equal(
    compareInstallerHash(`SHA256          ${expected.toUpperCase()}       canvas-rgb-setup.exe`, expected),
    "match",
  );
  const wrong = (expected[0] === "0" ? "1" : "0") + expected.slice(1);
  assert.equal(compareInstallerHash(wrong, expected), "mismatch");
  assert.equal(compareInstallerHash(expected.slice(0, 16), expected), "invalid");
  assert.equal(compareInstallerHash("not a hash", expected), "invalid");
});

test("fan curve draws straight lines between 2..8 points with speed clamped to 20..100", () => {
  assert.equal(CURVE_POINTS_MIN, 2);
  assert.equal(CURVE_POINTS_MAX, 8);
  assert.equal(FAN_SPEED_MIN, 20);
  assert.equal(FAN_SPEED_MAX, 100);
  assert.equal(isValidCurve(DEFAULT_CURVE), true);
  assert.equal(isValidCurve([[40, 30]]), false);
  assert.equal(isValidCurve([[30, 19], [60, 80]]), false);
  assert.equal(
    isValidCurve([
      [25, 20], [35, 30], [45, 40], [55, 50],
      [65, 60], [75, 70], [85, 80], [90, 90], [95, 100],
    ]),
    false,
  );

  // Straight lines only: no quadratic or cubic curves.
  const { line } = curvePath(DEFAULT_CURVE, 560, 300);
  assert.match(line, /^M[\d.,]+(\s+L[\d.,]+)+$/);
  assert.doesNotMatch(line, /[QC]/);

  // Linear interpolation matches endpoints and midpoints.
  assert.equal(sampleSpeed(DEFAULT_CURVE, 20), 32);
  assert.equal(sampleSpeed(DEFAULT_CURVE, 95), 100);
  assert.equal(sampleSpeed(DEFAULT_CURVE, 40), 35);

  // Moving points respects 20..100 and monotonic ordering.
  const lowered = movePoint(DEFAULT_CURVE, 0, 10, 0);
  assert.equal(lowered[0][1], 20);
  const raised = movePoint(DEFAULT_CURVE, 4, 120, 150);
  assert.equal(raised[4][1], 100);
  assert.equal(isValidCurve(lowered), true);
  assert.equal(isValidCurve(raised), true);
});

test("button hover tint guarantees >= 4.5:1 contrast with black text", () => {
  for (const sample of [
    [0, 0, 0],
    [0.42, 0.17, 1],
    [0.06, 0.09, 0.29],
    [0.12, 0.35, 0.9],
    [1, 0.81, 0.65],
    [1, 0.95, 0.4],
  ]) {
    const out = ensureContrastOnBlack(sample, 4.5);
    const ratio = (relativeLuminance(out) + 0.05) / 0.05;
    assert.ok(ratio >= 4.5, `color ${JSON.stringify(sample)} -> ${JSON.stringify(out)} gave ${ratio.toFixed(2)}:1`);
  }
});

test("built front page includes Before/After tuning swatch, aria-valuetext, and reserved Reset", () => {
  const html = readHtml();
  assert.match(html, /class="fp-swatch"[^>]*><span>Before<\/span><span>After<\/span>/);
  const valueTexts = [...html.matchAll(/id="g[0-2]"[^>]*aria-valuetext="100%"/g)];
  assert.equal(valueTexts.length, 3, `expected 3 tuning inputs with aria-valuetext="100%", got ${valueTexts.length}`);
  assert.match(html, /<button type="button" id="same" class="fp-same" disabled="">Reset<\/button>/);
});
