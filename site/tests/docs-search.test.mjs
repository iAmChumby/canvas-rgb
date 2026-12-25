// The docs search must hand every fetched entry's keywords to the command palette,
// so a word that appears only in a page summary finds its page (#939).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const docsSearch = fs.readFileSync(path.join(site, "src", "components", "docs", "DocsSearch.tsx"), "utf8");

test("the docs search passes the fetched keywords to the command palette (#939)", () => {
  assert.match(docsSearch, /keywords:\s*entry\.keywords/, "DocsSearch drops entry.keywords when it builds a Command");
});

test("the docs tree filter searches route titles and descriptions, not only paths (#939)", () => {
  const docsTree = fs.readFileSync(path.join(site, "src", "components", "docs", "DocsTree.tsx"), "utf8");
  assert.match(docsTree, /route\.title/, "the routes filter ignores route titles");
  assert.match(docsTree, /Object\.values\(route\.descriptions\)/, "the routes filter ignores route descriptions");
});
