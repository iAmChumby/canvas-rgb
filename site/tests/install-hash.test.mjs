// The install page and the release carry the build's hash, character for character (issues #83 and #91
// item 5). A page that differs by one character advertises a download the build did not check.
//
// Node's built-in runner, as the other site tests: no framework, no dependency. check-install.mjs
// runs the same check on the built page in CI (Pages, "Check the install section"); the check
// lives in its own module so this case runs on a page written here, with no build.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { checkInstallDownloadLink, checkInstallHashes, checkReleaseHash } from "../scripts/install-checks.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const repo = path.resolve(site, "..");

const sha256 = "d5f9a214be255c0fb22ece46636a51df6188b0c74847f7fb511293975234e57d";
const setup = { version: "0.18.1", file: "canvas-rgb-setup-0.18.1.exe", sha256 };

/** A page holding `hash` where the built page holds it: the code block and the check command. */
function page(hash) {
  return (
    "<main><code>" +
    hash +
    "</code><button>Get-FileHash .\\canvas-rgb-setup-0.18.1.exe</button></main>"
  );
}

/** `text` with the character at `at` changed to a different hex digit. */
function oneCharacterOff(text, at) {
  const other = text[at] === "0" ? "1" : "0";
  return text.slice(0, at) + other + text.slice(at + 1);
}

test("a page that shows the release's hash passes both hash checks", () => {
  const r = checkInstallHashes(page(sha256), setup);
  assert.deepEqual(r.fail, []);
  assert.equal(r.ok.length, 2);
});

test("a page whose hash differs by one character fails (#91 item 5)", () => {
  // The first character, one in the middle, and the last: a comparison that only looks at the
  // start of the hash would pass the last two.
  for (const at of [0, 31, 63]) {
    const r = checkInstallHashes(page(oneCharacterOff(sha256, at)), setup);
    assert.equal(r.fail.length, 1, `a change at position ${at} must fail`);
    assert.equal(r.ok.length, 1, `a change at position ${at} must fail`);
    assert.match(r.fail[0], /^the page shows the hash /);
    // The failed line names the hash the build used, so a reader sees what was expected.
    assert.ok(r.fail[0].includes(sha256), `the failure must name the build's hash: ${r.fail[0]}`);
  }
});

test("a page with only the start of the hash fails: all 64 characters are shown", () => {
  const r = checkInstallHashes(page(sha256.slice(0, 8)), setup);
  assert.equal(r.fail.length, 1);
});

test("a page with the hash split in two, or with no hash, fails", () => {
  const split = page(sha256.slice(0, 32) + "</code><code>" + sha256.slice(32));
  assert.equal(checkInstallHashes(split, setup).fail.length, 1);
  assert.equal(checkInstallHashes(page(""), setup).fail.length, 1);
});

test("a build hash that is not 64 lowercase hex characters fails, and the page cannot rescue it", () => {
  const r = checkInstallHashes(page("not-a-hash"), { ...setup, sha256: "not-a-hash" });
  assert.equal(r.ok.length, 1); // the page does show that text; the hash check is what failed
  assert.equal(r.fail.length, 1);
  assert.match(r.fail[0], /^the hash the build used is 64 hex characters /);

  const both = checkInstallHashes(page("something else"), { ...setup, sha256: "UNSET" });
  assert.equal(both.ok.length, 0);
  assert.equal(both.fail.length, 2);
});

test("the release's hash must match the build's, every character", () => {
  assert.equal(checkReleaseHash(sha256, setup).passed, true);
  for (const at of [0, 31, 63]) {
    const off = sha256.slice(0, at) + (sha256[at] === "0" ? "1" : "0") + sha256.slice(at + 1);
    const r = checkReleaseHash(off, setup);
    assert.equal(r.passed, false, `a release hash off at ${at} passed`);
    assert.ok(r.message.includes(off), "the line names the release's hash");
  }
  assert.equal(checkReleaseHash(undefined, setup).passed, false);
});

test("the install Download link must point at the pinned release asset, not releases/latest", () => {
  const expected = `https://github.com/iAmChumby/canvas-rgb/releases/download/v${setup.version}/${setup.file}`;
  const pinned = `<section id="install"><a class="btn btn-primary" href="${expected}">Download</a></section>`;
  assert.equal(checkInstallDownloadLink(pinned, setup).passed, true);

  const latest = `<section id="install"><a class="btn btn-primary" href="https://github.com/iAmChumby/canvas-rgb/releases/latest">Download</a></section>`;
  const rLatest = checkInstallDownloadLink(latest, setup);
  assert.equal(rLatest.passed, false);
  assert.match(rLatest.message, /releases\/latest/);

  const wrongVer = `<section id="install"><a class="btn btn-primary" href="https://github.com/iAmChumby/canvas-rgb/releases/download/v0.18.2/canvas-rgb-setup-0.18.2.exe">Download</a></section>`;
  assert.equal(checkInstallDownloadLink(wrongVer, setup).passed, false);

  // Hero's Download button outside #install must not satisfy or break the install check.
  const withHero = `<section id="top"><a href="https://github.com/iAmChumby/canvas-rgb/releases/latest">Download ${setup.version}</a></section>${pinned}`;
  assert.equal(checkInstallDownloadLink(withHero, setup).passed, true);

  // Versioned Download button label inside #install passes too.
  const versioned = `<section id="get"><div id="install"><a class="fp-btn go" href="${expected}">Download ${setup.version}</a></div></section>`;
  assert.equal(checkInstallDownloadLink(versioned, setup).passed, true);
});

test("Install.tsx pins its Download link to the single version that set-version.ps1 rewrites", () => {
  const installSrc = fs.readFileSync(path.join(site, "src", "components", "Install.tsx"), "utf8");
  const setVersionSrc = fs.readFileSync(path.join(repo, "tools", "set-version.ps1"), "utf8");

  assert.doesNotMatch(installSrc, /releases\/latest/, "Install.tsx must not link to releases/latest");
  assert.match(installSrc, /releases\/download\/v\$\{VERSION\}\/\$\{SETUP\}/, "Install.tsx must build its download URL from VERSION and SETUP");

  // Extract the exact Install.tsx pattern from tools/set-version.ps1 and simulate a version bump.
  const line = setVersionSrc
    .split(/\r?\n/)
    .find((l) => l.includes("site/src/components/Install.tsx"));
  assert.ok(line, "tools/set-version.ps1 must have a rule for site/src/components/Install.tsx");
  const patMatch = /Pattern = '([^']+)'/.exec(line);
  assert.ok(patMatch, "could not read Install.tsx pattern from tools/set-version.ps1");
  const re = new RegExp(patMatch[1], "g");

  const hits = [...installSrc.matchAll(re)];
  assert.equal(hits.length, 1, `expected 1 set-version.ps1 match in Install.tsx, found ${hits.length}`);
  const oldVersion = hits[0][2];
  const bumped = installSrc.replace(re, (_, a, _v, b) => `${a}9.9.9${b}`);
  assert.ok(!bumped.includes(oldVersion), `after rewriting with set-version.ps1, old version ${oldVersion} remains in Install.tsx`);
});
