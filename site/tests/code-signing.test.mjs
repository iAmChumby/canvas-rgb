// Code signing policy page and warning wording (#1105).
// Verifies what a visitor sees before the project is accepted by a signing program:
//   - Install, README and the policy page explain SmartScreen, Smart App Control and SHA-256;
//   - Home page (Install and Footer) links to "Code signing policy";
//   - Policy page lists Authors, Reviewers and Approvers as iAmChumby, with no email address;
//   - No SignPath attribution line or acceptance claim appears yet.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const repo = path.resolve(site, "..");
const read = (base, rel) => fs.readFileSync(path.join(base, rel), "utf8");
const norm = (s) => s.replace(/\s+/g, " ");

const POLICY_REL = "src/app/code-signing/page.tsx";
const EMAIL_RE = /[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}/i;
const ACCEPTANCE_RE = /Free code signing provided by|certificate by SignPath|accepted by SignPath|signed by SignPath/i;

test("Install section and README explain SmartScreen, Smart App Control and SHA-256 (#1105)", () => {
  const install = norm(read(site, "src/components/Install.tsx"));
  const readme = norm(read(repo, "README.md"));

  assert.match(install, /The setup file is not signed yet, so Windows warns about it\./);
  assert.match(install, /More info, then Run anyway\./);
  assert.match(install, /Smart App Control is on, it blocks unsigned apps and offers no way past\./);
  assert.match(install, /Check the SHA-256 on this page before you run the file\./);

  assert.match(readme, /The setup file is not signed yet, so Windows warns about it\./);
  assert.match(readme, /More info, then Run anyway\./);
  assert.match(readme, /Smart App Control is on, it blocks unsigned apps and offers no way past\./);
  assert.match(readme, /SHA-256/);
});

test("Install and Footer link to Code signing policy without claiming SignPath acceptance (#1105)", () => {
  const install = read(site, "src/components/Install.tsx");
  const footer = read(site, "src/components/Footer.tsx");

  assert.match(install, /Code signing policy/);
  assert.match(install, /\/code-signing/);
  assert.match(footer, /Code signing policy/);
  assert.match(footer, /\/code-signing/);
  assert.doesNotMatch(install, ACCEPTANCE_RE);
  assert.doesNotMatch(footer, ACCEPTANCE_RE);
});

test("Code signing policy page includes roles, privacy link, no email and no SignPath attribution (#1105)", () => {
  const full = path.join(site, POLICY_REL);
  assert.ok(fs.existsSync(full), `${POLICY_REL} is missing`);
  const page = read(site, POLICY_REL);

  assert.match(page, /Code signing policy/);
  assert.match(page, /Authors/);
  assert.match(page, /Reviewers/);
  assert.match(page, /Approvers/);
  assert.match(page, /iAmChumby/);
  assert.match(page, /two-factor|multi-factor/i);
  assert.match(page, /manual approval/i);
  // Nothing is signed yet: the signing rules are written as what happens once it starts.
  assert.ok(page.indexOf("Manual approval:") > page.indexOf("Once signing starts"));
  assert.match(page, /docs\/privacy\.md/);
  assert.doesNotMatch(page, EMAIL_RE, "code signing policy must not contain an email address");
  assert.doesNotMatch(page, ACCEPTANCE_RE, "must not add SignPath attribution or claim acceptance yet");
  assert.doesNotMatch(page, /SignPath/i, "must not mention SignPath until accepted");
});

test("built code-signing HTML renders cleanly with roles and no email or SignPath attribution (#1105)", () => {
  const outFile = path.join(site, "out", "code-signing", "index.html");
  assert.ok(fs.existsSync(outFile), "site/out/code-signing/index.html is missing; build the site first");
  const html = fs
    .readFileSync(outFile, "utf8")
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "")
    .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, "");
  assert.match(html, /class="site-header"/);
  assert.match(html, /class="site-footer"/);
  assert.match(html, /Code signing policy/);
  assert.match(html, /Authors/);
  assert.match(html, /Reviewers/);
  assert.match(html, /Approvers/);
  assert.match(html, /iAmChumby/);
  assert.match(html, /Smart App Control/);
  assert.doesNotMatch(html, EMAIL_RE);
  assert.doesNotMatch(html, ACCEPTANCE_RE);
  assert.doesNotMatch(html, /SignPath/i);
});
