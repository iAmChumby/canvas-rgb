// Guards for the front page's "What it works with" section (#1152):
// - Hardware sits above Install on the home page, with no duplicate Download key
// - Hero's Download button jumps to #hardware instead of leaving for releases/latest
// - Every board in app/web/src/lib/fanBoards.ts appears on the built home page inside a closed
//   <details> disclosure, with the count derived from the list rather than hand-typed
// - Internal protocol/chip words stay off the front page
// - The Intel disclaimer reads accurately
// - README and Features avoid "for good" / "unlisted settings" and match the peripheral adapters
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const repo = path.resolve(site, "..");
const read = (rel) => fs.readFileSync(path.join(site, rel), "utf8");

function readFanBoards() {
  const src = fs.readFileSync(path.join(repo, "app", "web", "src", "lib", "fanBoards.ts"), "utf8");
  const ownerLine = src.split(/\r?\n/).find((l) => l.includes("export const OWNER_FAN_BOARD"));
  assert.ok(ownerLine, "OWNER_FAN_BOARD missing from fanBoards.ts");
  const ownerMatch = /\{ name: "([^"]+)", code: "([^"]+)" \}/.exec(ownerLine);
  assert.ok(ownerMatch, "OWNER_FAN_BOARD entry could not be parsed");
  const owner = { name: ownerMatch[1], code: ownerMatch[2] };

  const block = /export const FAN_BOARDS[\s\S]*?=\s*\[([\s\S]*?)\];/.exec(src)?.[1] ?? "";
  const boards = [...block.matchAll(/\{ name: "([^"]+)", code: "([^"]+)" \}/g)].map((m) => ({
    name: m[1],
    code: m[2],
  }));
  assert.ok(boards.length > 1, "FAN_BOARDS list could not be parsed");
  return { owner, boards };
}

function visibleText(html) {
  return html
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/g, "")
    .replace(/<style\b[^>]*>[\s\S]*?<\/style>/g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&amp;/g, "&")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/\s+/g, " ");
}

test("the home page places Hardware before Install and Hero jumps to #hardware (#1152)", () => {
  const page = read("src/app/page.tsx");
  const hw = page.indexOf("<Hardware />");
  const install = page.indexOf("<Install />");
  assert.notEqual(hw, -1, "<Hardware /> missing from site/src/app/page.tsx");
  assert.notEqual(install, -1, "<Install /> missing from site/src/app/page.tsx");
  assert.ok(hw < install, "<Hardware /> must appear before <Install />");

  const hero = read("src/components/Hero.tsx");
  assert.match(hero, /href="#hardware"/, "Hero Download link must target #hardware");
  assert.doesNotMatch(hero, /releases\/latest/, "Hero Download link must not jump straight to releases/latest");
});

test("Hardware.tsx derives the board count from FAN_BOARDS, stays plain, and has no Download key (#1152)", () => {
  const hw = read("src/components/Hardware.tsx");
  assert.match(hw, /@editor\/lib\/supportedDevices/, "Hardware.tsx must read supportedDevices.ts");
  assert.match(hw, /@editor\/lib\/fanBoards/, "Hardware.tsx must read fanBoards.ts");
  assert.match(hw, /OTHER_FAN_BOARDS\.length/, "Hardware.tsx must compute the count from FAN_BOARDS");
  assert.doesNotMatch(hw, /\b34\s+(?:more|boards)\b/, "Hardware.tsx must not hard-code the count 34");
  assert.doesNotMatch(hw, /<svg\b/i, "Hardware.tsx must not draw inline SVGs");
  assert.doesNotMatch(hw, /Download/, "Hardware.tsx must not duplicate the Download key");
  assert.match(hw, /<details\b/, "Hardware.tsx must put the board list in a native <details>");
  assert.match(hw, /Intel has not\s+been tried on a Windows PC yet\./, "Hardware.tsx must state the Windows Intel disclaimer");
});

test("the built home page renders What it works with above Install with closed board details (#1152)", () => {
  const htmlFile = path.join(site, "out", "index.html");
  assert.ok(fs.existsSync(htmlFile), "no built out/index.html; build the site first");
  const html = fs.readFileSync(htmlFile, "utf8");
  const text = visibleText(html);

  const hwAt = html.indexOf('id="hardware"');
  const installAt = html.indexOf('id="install"');
  assert.ok(hwAt !== -1 && installAt !== -1 && hwAt < installAt, "#hardware must come before #install in out/index.html");

  const hwSection = html.slice(hwAt, installAt);
  const detailsTag = /<details\b[^>]*>/.exec(hwSection);
  assert.ok(detailsTag, "missing <details> in #hardware");
  assert.doesNotMatch(detailsTag[0], /\bopen\b/i, "the board list <details> must be closed in the built HTML");
  assert.doesNotMatch(hwSection, />Download</, "#hardware must not render a Download key");

  const { owner, boards } = readFanBoards();
  const others = boards.filter((b) => !(b.name === owner.name && b.code === owner.code));
  const hwText = visibleText(hwSection);
  assert.ok(hwText.includes("What it works with"), "missing heading What it works with");
  assert.ok(hwText.includes(`Fan control: MSI ${owner.name}. ${others.length} more MSI boards after a test in the app.`), "missing single-line fan control summary");
  assert.ok(hwText.includes(`See the ${others.length} boards`), "missing derived summary label");
  for (const board of others) {
    assert.ok(hwText.includes(board.name) && hwText.includes(board.code), `missing board ${board.name} (${board.code})`);
  }
  assert.ok(hwText.includes("Intel has not been tried on a Windows PC yet."), "missing Intel Windows disclaimer");
  assert.ok(hwText.includes("Windows 11 only."), "missing Windows 11 only line");

  for (const word of ["XInput", "DInput", "vendor channel", "ROYUAN"]) {
    assert.ok(!new RegExp(`\\b${word}\\b`, "i").test(text), `front page must not contain "${word}"`);
  }
});

test("README and Features avoid 'for good' and 'unlisted settings' and match the peripheral adapters (#1152)", () => {
  const readme = fs.readFileSync(path.join(repo, "README.md"), "utf8");
  const features = read("src/components/Features.tsx");
  assert.doesNotMatch(readme, /stay closed for good/i, "README.md must not say stay closed for good");
  assert.doesNotMatch(features, /stay closed for good/i, "Features.tsx must not say stay closed for good");
  assert.doesNotMatch(readme, /unlisted settings/i, "README.md must name what still needs the maker's app");
  assert.doesNotMatch(features, /unlisted settings/i, "Features.tsx must name what still needs the maker's app");
  assert.match(readme, /mouse's button map/, "README.md must name the mouse's button map");
  assert.match(readme, /active profile's\r?\nfour paddles/, "README.md must match 8BitDo paddle-only mapping");
  assert.match(readme, /controller's other buttons and motor strengths/, "README.md must name 8BitDo's other buttons and motors");
  assert.match(readme, /buttons, sticks, triggers and battery/, "README.md must match BLUETOOTH_NO_SETTINGS");
  assert.match(features, /2\.4G receiver \(or a USB cable for the Ultimate 2\)/, "Features.tsx must name receiver/cable requirement");
  assert.match(features, /Firmware updates, the mouse's button map, and the controller's other buttons and motor strengths still need the maker's app/, "Features.tsx must name what still needs the maker's app");
});
