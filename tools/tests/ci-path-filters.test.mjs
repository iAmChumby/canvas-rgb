// A file a CI job's tests read has to be in that job's path filter in .github/workflows/ci.yml,
// or a pull request that changes it skips the job and main goes red after the merge (#689, #693).
//
// What this sees: a repository path written as a string in one of a job's test files, resolved from
// the repository root, the file's folder, app/web or the file's crate, and the segments of one
// join/resolve/Combine call. Comment lines are ignored.
// What it cannot see: a path built from variables, `.join("..")` chains, a folder walk, a `git ls-files`
// sweep, or a file a test reaches through code it imports or runs. Those go in ALSO_READS by hand,
// and nothing checks that the table is complete.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
const tracked = execFileSync("git", ["ls-files", "-z"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 })
  .split("\0")
  .filter(Boolean);
const files = new Set(tracked);
const folders = new Set();
for (const file of tracked) {
  const parts = file.split("/");
  for (let i = 2; i < parts.length; i++) folders.add(parts.slice(0, i).join("/"));
}
const read = (file) => fs.readFileSync(path.join(root, file), "utf8").replace(/\r\n/g, "\n");

/** The test files (and check scripts) each path filter's jobs run, by filter name. */
const TESTS = {
  editor: [/^app\/web\/(src|scripts)\/.*\.test\.(tsx?|mjs)$/, /^tools\/(nav|rail|bar|font|overflow)-check\.mjs$/],
  rust: [/^(crates|app\/src-tauri|tools\/poison-compare)\/.*\.rs$/, /^tools\/tests\/SkillDoc\.Tests\.ps1$/],
  "rust-release": [/^crates\/canvas-html\/tests\/effects\.rs$/, /^crates\/canvas-daemon\/tests\/tile_quality\.rs$/],
  installer: [/^installer\/tests\/.*\.ps1$/],
  versions: [/^tools\/set-version\.ps1$/],
  site: [/^site\/(tests|scripts)\/.*\.mjs$/, /^site\/next\.config\.ts$/],
};

/** Reads the scan cannot see: the file that reads, and what it reads (a glob over tracked files). */
const ALSO_READS = [
  // Source walkers.
  ["rust", "crates/canvas-svc/tests/process_launch.rs", "{crates,app/src-tauri,installer,tools}/**/*.{rs,ps1,iss,cmd,bat}"],
  ["rust", "crates/canvas-svc/tests/timing_class.rs", "{crates,app/src-tauri/src}/**/*.rs"],
  ["rust", "crates/canvas-client/tests/privacy_allowlist.rs", "{app/web/src,installer,app/src-tauri/src}/**"],
  // Paths built from a variable.
  ["installer", "installer/tests/Detect.Tests.ps1", "{README.md,docs/thanks.md}"],
  ["installer", "installer/tests/Detect.Tests.ps1", "crates/canvas-svc/src/pawnio*.rs"],
  ["versions", "tools/set-version.ps1", "{Cargo.toml,crates/*/Cargo.toml,tools/poison-compare/Cargo.toml}"],
  ["site", "site/scripts/gen-agent-docs.mjs", "crates/canvas-daemon/src/api/mod.rs"],
  // Inputs to the editor job's "Generate third-party notices" step (.github/workflows/ci.yml).
  ["editor", ".github/workflows/ci.yml", "about.toml"],
  ["editor", ".github/workflows/ci.yml", "about.hbs"],
  ["editor", ".github/workflows/ci.yml", "tools/fix-rust-notice-holders.mjs"],
  ["editor", ".github/workflows/ci.yml", "tools/generate-credits.mjs"],
  ["editor", "tools/fix-rust-notice-holders.mjs", "tools/rust-copyright.json"],
  ["editor", "tools/generate-credits.mjs", "docs/thanks.md"],
];

/** Paths the scan finds that a filter leaves out on purpose: [filter, path, why]. */
const NOT_READ = [
  ["installer", "crates/canvas-svc/src", "Detect.Tests.ps1 reads only pawnio*.rs from this folder (in ALSO_READS)"],
];

function globRegex(glob) {
  const body = glob.replace(/\*\*\/|\*\*|\*|\{[^}]*\}|[.+?^$()|[\]\\]/g, (m) => {
    if (m === "**/") return "(?:.*/)?";
    if (m === "**") return ".*";
    if (m === "*") return "[^/]*";
    if (m[0] === "{") return `(?:${m.slice(1, -1).split(",").map((a) => globRegex(a).source.slice(1, -1)).join("|")})`;
    return `\\${m}`;
  });
  return new RegExp(`^${body}$`);
}

/** `filters:` of the changes job, as { name: [regex] }. */
function filtersOf(workflow) {
  const out = {};
  let name = null;
  const block = workflow.slice(workflow.indexOf("filters: |")).split("\n").slice(1);
  for (const line of block) {
    if (/^\s*(#.*)?$/.test(line)) continue;
    const key = line.match(/^ {12}([\w-]+):$/);
    const glob = line.match(/^ {14}- '([^']+)'$/);
    if (key) out[(name = key[1])] = [];
    else if (glob) out[name].push(globRegex(glob[1]));
    else break;
  }
  return out;
}

/** The repository paths a test file names. */
function pathsNamedIn(file) {
  let source = read(file);
  // Product sources count only from their test module down.
  if (file.endsWith(".rs") && !/\/tests?\/|_tests?\.rs$/.test(file)) {
    const at = source.indexOf("#[cfg(test)]");
    source = at < 0 ? "" : source.slice(at);
  }
  source = source.replace(/<#[\s\S]*?#>/g, "").replace(/^\s*(\/\/|\/\*|\* |#(?!\[)).*$/gm, "");
  const literal = /(["'`])((?:(?!\1)[^\n]){2,200})\1/g;
  const named = [...source.matchAll(literal)].map((m) => m[2]);
  for (const call of source.matchAll(/(?:join|resolve|Combine)\(([^()\n]*(?:\([^()\n]*\))?[^()\n]*)\)/g))
    named.push([...call[1].matchAll(literal)].map((m) => m[2]).join("/"));
  const bases = [".", path.posix.dirname(file), "app/web", file.split("/").slice(0, 2).join("/")];
  const out = new Set();
  for (let name of named) {
    name = name.replace(/\\+/g, "/").replace(/^\//, "").replace(/\/$/, "");
    // A bare name counts only as a file in the repository root: resolved against a test's own
    // folder, every "package.json" and "lib.rs" would name a neighbour of the test.
    for (const base of name.includes("/") ? bases : ["."]) {
      const hit = path.posix.join(base, name);
      if (files.has(hit) || folders.has(hit)) {
        out.add(hit);
        break;
      }
    }
  }
  return out;
}

/** Every read that a filter does not cover, as "filter: path (read by file)". */
export function uncovered(workflow) {
  const filters = filtersOf(workflow);
  const found = [];
  const covered = (filter, file) => filters[filter].some((re) => re.test(file));
  for (const [filter, patterns] of Object.entries(TESTS)) {
    for (const test of tracked.filter((f) => patterns.some((re) => re.test(f)))) {
      for (const hit of pathsNamedIn(test)) {
        if (NOT_READ.some(([f, p]) => f === filter && p === hit)) continue;
        const under = files.has(hit) ? [hit] : tracked.filter((f) => f.startsWith(`${hit}/`));
        if (!under.every((f) => covered(filter, f))) found.push(`${filter}: ${hit} (read by ${test})`);
      }
    }
  }
  for (const [filter, reader, glob] of ALSO_READS) {
    const re = globRegex(glob);
    const missed = tracked.find((f) => re.test(f) && !covered(filter, f));
    if (missed) found.push(`${filter}: ${missed} (read by ${reader}, as ${glob})`);
  }
  return found;
}

const workflow = read(".github/workflows/ci.yml");

test("every file a job's tests read is in that job's path filter", () => {
  assert.deepEqual(uncovered(workflow), [], "add each path to the named filter in .github/workflows/ci.yml");
});

test("the check finds a filter entry that was removed (the #689 shape and #693's)", () => {
  for (const [line, expected] of [
    ["- 'crates/canvas-daemon/src/thumbnail.rs'", /^editor: crates\/canvas-daemon\/src\/thumbnail\.rs .*still\.test\.ts/m],
    ["- 'crates/canvas-svc/src/pawnio*.rs'", /^installer: crates\/canvas-svc\/src\/pawnio/m],
  ]) {
    assert.ok(workflow.includes(line), `${line} is no longer in ci.yml`);
    assert.match(uncovered(workflow.replace(line, "- 'nothing'")).join("\n"), expected);
  }
});

test("every filtered job is in the tables, and no table entry is stale", () => {
  const filters = Object.keys(filtersOf(workflow)).filter((name) => name !== "ci").sort();
  assert.deepEqual(filters, Object.keys(TESTS).sort());
  const used = new Set([...workflow.matchAll(/needs\.changes\.outputs\.(\w+) == 'true'/g)].map((m) => m[1].replace("_", "-")));
  used.delete("all");
  assert.deepEqual([...used].sort(), filters);
  for (const [, reader, glob] of ALSO_READS) {
    assert.ok(files.has(reader), `${reader} is gone`);
    assert.ok(tracked.some((f) => globRegex(glob).test(f)), `${glob} matches no file`);
  }
  for (const [filter, hit] of NOT_READ) {
    const still = tracked.filter((f) => TESTS[filter].some((re) => re.test(f))).some((f) => pathsNamedIn(f).has(hit));
    assert.ok(still, `no ${filter} test names ${hit} any more`);
  }
});
