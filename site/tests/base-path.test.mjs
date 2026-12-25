// Next's router and Link add the base path (/canvas-rgb) themselves, so an address that already
// carries it opens a page that does not exist (#956). Plain anchors, fetches and images do need it.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const src = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "src");
const files = fs
  .readdirSync(src, { recursive: true })
  .map(String)
  .filter((name) => /\.tsx?$/.test(name));

const PREFIXED = /\brouter\.(?:push|replace|prefetch)\([^;]*?(?:\bBASE\b|\bwithBase\b|\/canvas-rgb)|<Link\b[^>]*?\bhref=\{?[^>]*?(?:\bBASE\b|\bwithBase\b|\/canvas-rgb)/;

test("the check recognises an address with the base path added twice (#956)", () => {
  assert.match("router.push(`${BASE}${entry.href}`);", PREFIXED);
  assert.match('<Link className="x" href={withBase(url)}>', PREFIXED);
  assert.doesNotMatch("router.push(entry.href);", PREFIXED);
});

test("no router call or Link adds the base path a second time (#956)", () => {
  assert.ok(files.length > 20, `only ${files.length} source files found`);
  const wrong = files.filter((name) => PREFIXED.test(fs.readFileSync(path.join(src, name), "utf8")));
  assert.deepEqual(wrong, []);
});
