// The plain guides (#1132): each one exists, speaks plainly, and names only things the code has.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as data from "../src/lib/docs-data.mjs";
import { parseMarkdown } from "../src/lib/markdown.mjs";

const site = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const repo = path.resolve(site, "..");
const read = (file) => fs.readFileSync(path.join(repo, file), "utf8").replace(/\r\n/g, "\n");

const SLUGS = ["install", "first-scene", "effects", "fans", "from-signalrgb", "troubleshooting", "uninstall", "porting-from-signalrgb"];
const guide = (slug) => read(`site/content/guides/${slug}.md`);

test("all eight guides exist, in order, with a title and a summary", () => {
  assert.deepEqual(data.guides?.map((g) => g.slug), SLUGS);
  for (const g of data.guides) {
    assert.ok(g.title && g.summary, `${g.slug} needs a title and a summary`);
    assert.ok(data.pageByUrl.has(`/guides/${g.slug}`), `${g.slug} has no page`);
  }
});

test("no guide says daemon", () => {
  for (const slug of SLUGS) assert.doesNotMatch(guide(slug), /daemon/i, slug);
});

test("every canvas-rgb command in a guide exists", () => {
  const known = Object.keys(JSON.parse(read("site/content/docs/cli-reference.json")).commands);
  let seen = 0;
  for (const slug of SLUGS) {
    for (const [, line] of guide(slug).matchAll(/`canvas-rgb ([^`]+)`/g)) {
      const words = line.split(" ").filter((w) => /^[a-z][a-z-]*$/.test(w));
      const found = known.some((name) => name === words.slice(0, name.split("-").length).join("-") || name === words[0]);
      assert.ok(found, `${slug}: no command \`canvas-rgb ${line}\``);
      seen++;
    }
  }
  assert.ok(seen >= 2, "no commands were checked");
});

// A guide prints in bold only what a person can read on screen. Each of those must be in the
// app's, the tray's or Setup's source; the rest of the list is Windows' own words.
const WINDOWS_WORDS = ["More info", "Run anyway", "Install", "Finish", "Settings", "Apps", "Installed apps", "Uninstall", "Yes", "No", "Ctrl+Z", "canvas-rgb"];

function sources(dir) {
  return fs.readdirSync(path.join(repo, dir), { withFileTypes: true }).flatMap((entry) => {
    const at = `${dir}/${entry.name}`;
    if (entry.isDirectory()) return entry.name === "__tests__" ? [] : sources(at);
    return /\.(tsx?|rs|iss)$/.test(entry.name) ? [read(at)] : [];
  });
}

test("every button a guide names is on a screen", () => {
  const app = [...sources("app/web/src"), ...sources("app/src-tauri/src"), ...sources("installer/inno")]
    .join("\n")
    .replace(/&apos;/g, "'");
  const missing = [];
  for (const slug of SLUGS) {
    for (const [, name] of guide(slug).matchAll(/\*\*([^*\n]+)\*\*/g)) {
      const literal = name.replace(/ …$/, "");
      if (!WINDOWS_WORDS.includes(name) && !app.includes(literal)) missing.push(`${slug}: ${name}`);
    }
  }
  assert.deepEqual(missing, []);
});

test("the fan floor in the guide is the one in the code", () => {
  const floor = /DEFAULT_FLOOR_PERCENT: u8 = (\d+);/.exec(read("crates/canvas-proto/src/fans.rs"))[1];
  const said = [...guide("fans").matchAll(/below (\d+)%/g)].map((m) => m[1]);
  assert.deepEqual(said, [floor]);
});

test("the effect counts in the guide are the ones in the code", () => {
  const builtIn = /EFFECT_IDS: \[&str; (\d+)\]/.exec(read("crates/canvas-proto/src/consts.rs"))[1];
  const stock = /STOCK_EFFECTS[^=]*=\s*&?\[([\s\S]*?)\];/.exec(read("crates/canvas-daemon/src/user_effects.rs"))[1];
  const painting = (stock.match(/include_str!/g) ?? []).length;
  assert.match(guide("effects"), new RegExp(`has ${builtIn} built-in effects and ${painting} painting effects`));
});

test("the guides say Windows 11, as Setup does, and warn about the unsigned file", () => {
  assert.match(read("installer/inno/canvas-rgb.iss"), /Version\.Build < 22000/);
  assert.match(guide("install"), /You need Windows 11/);
  assert.match(guide("install"), /not signed/);
  assert.match(guide("install"), /Windows protected your PC/);
});

test("canvas-rgb says it is not SignalRGB's", () => {
  const line = "canvas-rgb is not affiliated with or endorsed by SignalRGB.";
  assert.ok(guide("from-signalrgb").includes(line));
  assert.ok(read("site/src/components/Footer.tsx").includes(line));
});

test("the effects page has one source, docs/effects.md", () => {
  assert.ok(!fs.existsSync(path.join(site, "content", "docs", "effects.md")), "the old copy is still there");
  const body = read("docs/effects.md").replace(/^# .*\n+/, "");
  assert.equal(data.sources.effects.body.trim(), body.trim());
  assert.equal(data.pageByUrl.get("/docs/effects").mdPath, "/docs/effects.md");
  assert.equal(read("site/public/docs/effects.md").replace(/^# .*\n+/, "").trim(), body.trim());
});

test("a list item that wraps onto more lines stays one item", () => {
  const [list, ...rest] = parseMarkdown("- one that\n  goes on\n- two\n");
  assert.deepEqual(list.items, ["one that goes on", "two"]);
  assert.equal(rest.length, 0);
});

test("the header and the footer lead to the guides", () => {
  for (const file of ["Header.tsx", "Footer.tsx", "docs/DocsHeader.tsx"]) {
    assert.match(read(`site/src/components/${file}`), /\/guides/, file);
  }
});
