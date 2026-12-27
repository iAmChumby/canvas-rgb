// Checks the Porting from SignalRGB guide (#1161). Matches chumby/guides' layout under
// site/content/guides/ and keeps every API claim faithful to the runtime on this branch.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as data from "../src/lib/docs-data.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const read = (file) => fs.readFileSync(path.join(site, file), "utf8").replace(/\r\n/g, "\n");

const GUIDE_FILE = "content/guides/porting-from-signalrgb.md";
const GUIDE_URL = "/guides/porting-from-signalrgb";

test("porting guide exists with guides frontmatter and generated twin", () => {
  assert.ok(fs.existsSync(path.join(site, GUIDE_FILE)), `${GUIDE_FILE} is missing`);
  const raw = read(GUIDE_FILE);
  const { meta } = data.readFrontMatter(raw);
  assert.equal(meta.title, "Porting from SignalRGB");
  assert.ok(meta.summary && meta.summary.length > 10, "guide needs a plain summary");
  assert.ok(Number(meta.order) > 0, "guide needs a positive order");
  assert.ok(data.pageByUrl?.has(GUIDE_URL), `${GUIDE_URL} is not registered in docs-data.mjs`);
  assert.ok(fs.existsSync(path.join(site, "public/guides/porting-from-signalrgb.md")), "missing .md twin");
  assert.ok(read("public/llms.txt").includes(`${GUIDE_URL}.md`), "missing from llms.txt");
});

test("porting guide uses plain user wording and no daemon jargon", () => {
  const raw = read(GUIDE_FILE);
  assert.doesNotMatch(raw, /\bdaemon\b/i);
  assert.match(raw, /canvas-rgb effects check/);
  assert.match(raw, /not affiliated with or endorsed by SignalRGB/i);
  assert.match(raw, /ask (its|the) author/i);
  assert.match(raw, /check.*before.*shar/i);
});

test("porting guide does not list supported APIs as missing", () => {
  const raw = read(GUIDE_FILE);
  const missingSection = raw.split("## What still does not work")[1]?.split("\n## ")[0] ?? "";
  assert.ok(missingSection.length > 20, "missing 'What still does not work' section");
  // Everything supported on this base must not appear as a bullet under missing features.
  for (const supported of ["ctx.clip", "shadowBlur", "createElement(\"canvas\")", "drawImage(canvas", "setInterval", "clearInterval", "clearTimeout", "engine.audio", "DOMContentLoaded"]) {
    const bulletLine = new RegExp(`^\\|?\\s*.*${supported.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}.*$`, "m");
    assert.doesNotMatch(missingSection, bulletLine, `${supported} is supported now and must not be listed as missing`);
  }
  // And the supported section names them.
  assert.match(raw, /## What already works now/);
  const worksSection = raw.split("## What already works now")[1]?.split("\n## ")[0] ?? "";
  for (const supported of ["clip", "shadowBlur", "createElement(\"canvas\")", "drawImage", "setInterval", "engine.audio", "load"]) {
    assert.ok(worksSection.includes(supported), `works section should mention ${supported}`);
  }
});

test("porting guide shows before-and-after code fixes", () => {
  const raw = read(GUIDE_FILE);
  const fences = raw.match(/```[a-z]*\n[\s\S]*?```/g) ?? [];
  assert.ok(fences.length >= 6, `expected before/after code blocks, found ${fences.length}`);
  assert.match(raw, /Before:/);
  assert.match(raw, /After:/);
});
