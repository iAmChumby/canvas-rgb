// Guards for the site frame fixes (#957): anchor scroll offset, code word/flag breaking and
// checksum scrolling, bounded native mobile disclosure in DocsTree, unique API area ids, and
// the styled 404 page.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, "..");
const read = (rel) => fs.readFileSync(path.join(site, rel), "utf8");

test("home sections offset anchor jumps by the header height variable (#957)", () => {
  const css = read("src/app/site.css");
  const block = /\.site-section\s*\{([\s\S]*?)\}/.exec(css);
  assert.ok(block, ".site-section rule is missing");
  assert.match(block[1], /scroll-margin-top:\s*var\(--header-h\)/);
});

test("checksum scrolls horizontally on one line instead of splitting mid-hash (#957)", () => {
  const install = read("src/components/Install.tsx");
  const css = read("src/app/site.css");
  assert.match(install, /<pre className="site-code-hash">/);
  const hashRule = /\.site-code pre\.site-code-hash\s*\{([\s\S]*?)\}/.exec(css);
  assert.ok(hashRule, ".site-code pre.site-code-hash rule is missing");
  assert.match(hashRule[1], /white-space:\s*pre\b/);
  assert.match(hashRule[1], /overflow-x:\s*auto/);
  assert.match(hashRule[1], /overflow-wrap:\s*normal/);
});

test("code examples keep hyphens whole, break before capitals, and put no wbr inside flag groups (#957)", () => {
  for (const rel of ["src/components/docs/HighlightedCode.tsx", "src/components/docs/BreakableText.tsx"]) {
    const src = read(rel);
    const sep = /const separator = "([^"]+)"/.exec(src);
    assert.ok(sep, `${rel} separator list is missing`);
    assert.ok(!sep[1].includes("-"), `${rel} still breaks after hyphens`);
  }
  for (const slug of ["scenes-create", "fans-set"]) {
    const html = read(`out/docs/cli/${slug}/index.html`);
    const nowrapSpans = [...html.matchAll(/<span class="token-nowrap">([\s\S]*?)<\/span>/g)].map((m) => m[1]);
    assert.ok(nowrapSpans.length > 0, `${slug} has no .token-nowrap spans`);
    for (const inner of nowrapSpans) {
      assert.doesNotMatch(inner, /<wbr\s*\/?>/i, `${slug} has <wbr> inside .token-nowrap: ${inner}`);
    }
  }
  const gettingStarted = read("out/docs/getting-started/index.html");
  assert.doesNotMatch(gettingStarted, /ErrorA<wbr/i, "getting-started splits -ErrorAction after A");
  assert.doesNotMatch(gettingStarted, /canvas-<wbr/i, "getting-started splits canvas-rgb at hyphen");
});

test("mobile route tree uses a native disclosure bounded to the viewport (#957)", () => {
  const tree = read("src/components/docs/DocsTree.tsx");
  const css = read("src/app/docs/docs.css");
  assert.match(tree, /<details className="a-tree-details"/);
  assert.match(tree, /<summary className="btn btn-sm a-tree-summary">/);
  assert.doesNotMatch(tree, /<Button[\s\S]*?a-tree-summary/);
  const openRule = /\.docs-root \.a-tree-details\[open\] \.a-tree-body\s*\{([\s\S]*?)\}/.exec(css);
  assert.ok(openRule, "open mobile tree rule is missing");
  assert.match(openRule[1], /max-height:/);
  assert.match(openRule[1], /overflow-y:\s*auto/);
});

test("no built HTML page has duplicate ids, and API overview shortcuts target main sections (#957)", () => {
  const outDir = path.join(site, "out");
  const dupes = [];
  let checked = 0;
  function walk(dir) {
    for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, ent.name);
      if (ent.isDirectory()) walk(full);
      else if (ent.name.endsWith(".html")) {
        checked++;
        const body = fs
          .readFileSync(full, "utf8")
          .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "")
          .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, "");
        const counts = new Map();
        for (const m of body.matchAll(/\sid="([^"]+)"/g)) {
          counts.set(m[1], (counts.get(m[1]) || 0) + 1);
        }
        const bad = [...counts.entries()].filter(([, c]) => c > 1);
        if (bad.length > 0) dupes.push(`${path.relative(outDir, full)}: ${JSON.stringify(bad)}`);
      }
    }
  }
  walk(outDir);
  assert.ok(checked >= 180, `only ${checked} built HTML pages checked`);
  assert.deepEqual(dupes, [], `duplicate ids found:\n${dupes.join("\n")}`);

  const api = read("out/docs/api/index.html");
  const main = /<main class="a-doc[\s\S]*?<\/main>/.exec(api)?.[0] ?? "";
  assert.ok(main, "API overview main element missing");
  const chips = [...api.matchAll(/class="c-key"[^>]*href="#([^"]+)"/g)].map((m) => m[1]);
  assert.equal(chips.length, 9, `expected 9 area shortcut chips, got ${chips.length}`);
  for (const id of chips) {
    assert.ok(main.includes(`id="${id}"`), `area shortcut #${id} has no target inside main.a-doc`);
  }
});

test("the exported 404 page renders inside the site frame with Home and Docs links (#957)", () => {
  const html = read("out/404.html");
  assert.match(html, /class="site-header"/);
  assert.match(html, /class="site-main site-not-found"/);
  assert.match(html, /class="site-footer"/);
  assert.match(html, />Home<\/a>/);
  assert.match(html, />Docs<\/a>/);
  assert.match(html, /Page not found/);
});
