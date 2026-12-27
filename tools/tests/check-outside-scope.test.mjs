// The check that keeps a pull request from a fork to hardware support (#1134). Every case builds real
// git commits with plumbing (no working tree, so names Windows cannot hold work too) and runs the
// script the way the CI job does.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
const script = path.join(root, "tools", "check-outside-scope.mjs");
const repo = fs.mkdtempSync(path.join(os.tmpdir(), "outside-scope-"));
test.after(() => fs.rmSync(repo, { recursive: true, force: true }));

const who = { GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@example.com", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@example.com" };
const git = (args, input) =>
  execFileSync("git", args, { cwd: repo, input, encoding: "utf8", env: { ...process.env, ...who }, stdio: ["pipe", "pipe", "pipe"] }).trim();
git(["init", "--quiet", "--bare"]);
git(["remote", "add", "origin", repo.replaceAll("\\", "/")]);

const blob = (text) => git(["hash-object", "-w", "--stdin"], text);

/** A tree from { "a/b.txt": "text" | [mode, sha] }. mktree takes any name, `..` included. */
function tree(files) {
  const here = [];
  const below = {};
  for (const [file, value] of Object.entries(files)) {
    const at = file.indexOf("/");
    if (at >= 0) (below[file.slice(0, at)] ??= {})[file.slice(at + 1)] = value;
    else {
      const [mode, sha] = Array.isArray(value) ? value : ["100644", blob(value)];
      here.push(`${mode} ${mode === "160000" ? "commit" : "blob"} ${sha}\t${file}`);
    }
  }
  for (const [name, inner] of Object.entries(below)) here.push(`040000 tree ${tree(inner)}\t${name}`);
  return git(["mktree", "-z", "--missing"], here.map((l) => `${l}\0`).join(""));
}

const commit = (files, ...parents) => git(["commit-tree", tree(files), ...parents.flatMap((p) => ["-p", p]), "-m", "x"]);

const BASE = {
  "crates/canvas-adapters/src/lib.rs": "pub mod a;\n",
  "crates/canvas-adapters/Cargo.toml": "[package]\n",
  "crates/canvas-svc/src/fans.rs": "fn fans() {}\n",
  ".github/workflows/ci.yml": "name: CI\n",
  "installer/inno/canvas-rgb.iss": "[Setup]\n",
  "tools/check-outside-scope.mjs": "// the check\n",
  NOTICE: "notice\n",
};
const base = commit(BASE);

/** Runs the check on a head commit, as the CI job does. */
function check(head, baseSha = base, extra = {}) {
  git(["update-ref", "refs/pull/1/head", head]);
  const run = spawnSync(process.execPath, [script], {
    cwd: repo,
    encoding: "utf8",
    env: { ...process.env, BASE_SHA: baseSha, HEAD_SHA: head, PR_NUMBER: "1", ...extra },
  });
  return { code: run.status, out: `${run.stdout}${run.stderr}` };
}

/** The base tree with changes; a value of null deletes the file. */
const changed = (changes, parent = base, from = BASE) => {
  const files = { ...from, ...changes };
  for (const [name, value] of Object.entries(files)) if (value === null) delete files[name];
  return commit(files, parent);
};

const passes = (changes) => {
  const run = check(changed(changes));
  assert.equal(run.code, 0, run.out);
  return run.out;
};
const fails = (changes, named) => {
  const run = check(changed(changes));
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes(named), `${named} is not named in:\n${run.out}`);
  return run.out;
};

test("a driver, a board entry, its docs and its changelog line pass", () => {
  passes({
    "crates/canvas-adapters/src/lib.rs": "pub mod a;\npub mod b;\n",
    "crates/canvas-adapters/src/b.rs": "// new driver\n",
    "crates/canvas-adapters/tests/fixtures/b.txt": "00\n",
    "crates/canvas-proto/src/fan_boards.rs": "// boards\n",
    "app/web/src/lib/supportedDevices.ts": "export {};\n",
    "app/web/src/lib/fanBoards.ts": "export {};\n",
    "docs/adapters.md": "a\n",
    "docs/protocols/b.md": "b\n",
    "docs/thanks.md": "c\n",
    NOTICE: "notice\nmore\n",
    "changelog.d/1.added.md": "- b (#1)\n",
  });
});

test("fan control, the installer, the workflows and the check itself fail and are named", () => {
  for (const file of [
    "crates/canvas-svc/src/fans.rs",
    "installer/inno/canvas-rgb.iss",
    ".github/workflows/ci.yml",
    "tools/check-outside-scope.mjs",
  ])
    fails({ [file]: "changed\n" }, file);
});

test("an outside file among allowed ones still fails", () => {
  const out = fails({ "docs/thanks.md": "c\n", "crates/canvas-svc/src/fans.rs": "x\n" }, "crates/canvas-svc/src/fans.rs");
  assert.ok(!out.includes("docs/thanks.md"), out);
});

test("a new probe passes and says a reviewer reads it before anyone runs it", () => {
  const out = passes({ "crates/canvas-adapters/examples/b_probe.rs": "fn main() {}\n" });
  assert.match(out, /read .* before anyone runs/i);
});

test("renames are judged on both sides", () => {
  const text = BASE["crates/canvas-svc/src/fans.rs"];
  fails({ "crates/canvas-svc/src/fans.rs": null, "crates/canvas-adapters/src/fans.rs": text }, "crates/canvas-svc/src/fans.rs");
  fails({ NOTICE: null, "installer/NOTICE": BASE.NOTICE }, "installer/NOTICE");
});

test("a deletion outside fails, one inside passes", () => {
  fails({ "crates/canvas-svc/src/fans.rs": null }, "crates/canvas-svc/src/fans.rs");
  passes({ "crates/canvas-adapters/src/lib.rs": null });
});

test("symlinks and submodules fail, inside the allowed folders too", () => {
  fails({ "crates/canvas-adapters/src/link.rs": ["120000", blob("../../canvas-svc/src/fans.rs")] }, "crates/canvas-adapters/src/link.rs");
  fails({ "crates/canvas-adapters/vendor": ["160000", base] }, "crates/canvas-adapters/vendor");
  // A file that turns into a symlink.
  fails({ NOTICE: ["120000", blob("docs/thanks.md")] }, "NOTICE");
});

test("a mode change fails", () => {
  fails({ NOTICE: ["100755", blob(BASE.NOTICE)] }, "NOTICE");
  fails({ "crates/canvas-adapters/src/run.sh": ["100755", blob("x\n")] }, "crates/canvas-adapters/src/run.sh");
});

test("manifests, the build script and dot files inside the adapter crate fail", () => {
  for (const file of [
    "crates/canvas-adapters/Cargo.toml",
    "crates/canvas-adapters/cargo.toml",
    "crates/canvas-adapters/examples/x/Cargo.toml",
    "crates/canvas-adapters/build.rs",
    "crates/canvas-adapters/Build.rs",
    "crates/canvas-adapters/.cargo/config.toml",
    "crates/canvas-adapters/rust-toolchain.toml",
    "crates/canvas-adapters/rust-toolchain",
    "crates/canvas-adapters/Cargo.toml.",
  ])
    fails({ [file]: "x\n" }, file);
});

test("the same name in another case is outside", () => {
  fails({ notice: "x\n" }, "notice");
  fails({ "Crates/canvas-adapters/src/b.rs": "x\n" }, "Crates/canvas-adapters/src/b.rs");
  fails({ "Docs/Adapters.md": "x\n" }, "Docs/Adapters.md");
});

test("a path with .. in it fails", () => {
  for (const file of ["crates/canvas-adapters/../canvas-svc/src/fans.rs", "docs/protocols/../../installer/x"])
    fails({ [file]: "x\n" }, "..");
});

test("odd characters fail, and a name is never printed as a workflow command", () => {
  for (const name of [
    "::error::pwned",
    "a\n::set-output name=x::y",
    "a\r::add-mask::z",
    "##[error]pwned",
    "$(touch pwned)",
    "a b",
    'q"uote',
    "back\\slash",
    "tab\there",
    "\u00fcmlaut",
    "a\u202Etxt.rs",
  ]) {
    const run = check(changed({ [`crates/canvas-adapters/src/${name}`]: "x\n" }));
    assert.equal(run.code, 1, `${JSON.stringify(name)}: ${run.out}`);
    assert.match(run.out, /^outside-scope: .*\n  crates\/canvas-adapters\/src\//, JSON.stringify(name));
    for (const line of run.out.split(/\r\n|\r|\n/)) {
      assert.ok(!line.trimStart().startsWith("::"), line);
      assert.ok(!line.includes("##["), line);
    }
    assert.ok(!fs.existsSync(path.join(repo, "pwned")));
  }
});

test("an outside file after thousands of allowed ones is still found", () => {
  // More than the 3000 files the pull request files API lists at all.
  const many = Object.fromEntries(Array.from({ length: 3100 }, (_, i) => [`crates/canvas-adapters/src/f${i}.rs`, ["100644", blob("x\n")]]));
  fails({ ...many, "tools/zzz.mjs": "x\n" }, "tools/zzz.mjs");
});

test("a change the merge would make is found when history has two merge bases", () => {
  // Two branches merged into each other both ways: a three-dot diff picks one base and can miss
  // what the other one shows.
  const a = changed({ "crates/canvas-svc/src/fans.rs": "a\n" });
  const b = changed({ "docs/thanks.md": "b\n" });
  const merged = { ...BASE, "crates/canvas-svc/src/fans.rs": "a\n", "docs/thanks.md": "b\n" };
  const main = commit(merged, b, a);
  for (const fans of ["a\n", BASE["crates/canvas-svc/src/fans.rs"]]) {
    const head = commit({ ...merged, "crates/canvas-svc/src/fans.rs": fans }, a, b);
    const run = check(head, main);
    assert.equal(run.code, 1, run.out);
    assert.ok(run.out.includes("crates/canvas-svc/src/fans.rs"), run.out);
  }
});

test("a base that moved on does not count against the pull request", () => {
  const main = changed({ "crates/canvas-svc/src/fans.rs": "newer\n" });
  const run = check(changed({ "docs/thanks.md": "c\n" }), main);
  assert.equal(run.code, 0, run.out);
});

test("anything the check cannot read fails", () => {
  const head = changed({ "docs/thanks.md": "c\n" });
  const missing = "1".repeat(40);
  for (const [run, what] of [
    [check(head, base, { HEAD_SHA: missing }), "a head that is not there"],
    [check(head, base, { BASE_SHA: missing }), "a base that is not there"],
    [check(head, base, { BASE_SHA: "main; echo x" }), "a base that is not a commit id"],
    [check(head, base, { PR_NUMBER: "1/../../heads/x" }), "a number that is not one"],
    [check(head, commit(BASE, commit({ a: "x" }))), "unrelated histories"],
    [check(base), "no changed files"],
  ]) {
    assert.equal(run.code, 1, `${what}: ${run.out}`);
    assert.match(run.out, /^outside-scope: /m, what);
  }
});

test("the job skips a branch of this repository and runs the base branch's copy of the check", () => {
  const workflow = fs.readFileSync(path.join(root, ".github", "workflows", "ci.yml"), "utf8").replace(/\r\n/g, "\n");
  assert.ok(!/^\s*pull_request_target:/m.test(workflow));
  const start = workflow.indexOf("\n  outside-scope:\n");
  assert.ok(start >= 0, "ci.yml has no outside-scope job");
  const rest = workflow.slice(start + 1).split("\n");
  const end = rest.findIndex((line, i) => i > 0 && /^ {0,2}\S/.test(line));
  const job = rest.slice(0, end < 0 ? undefined : end).join("\n");
  assert.match(job, /if: github\.event_name == 'pull_request' && github\.event\.pull_request\.head\.repo\.full_name != github\.repository\n/);
  assert.match(job, /permissions:\n {6}contents: read\n {4}steps:/);
  assert.match(job, /ref: \$\{\{ github\.event\.pull_request\.base\.sha \}\}/);
  assert.match(job, /persist-credentials: false/);
  assert.match(job, /run: node tools\/check-outside-scope\.mjs\n?/);
  assert.ok(!/run:.*\$\{\{/.test(job), "nothing from the event is pasted into a script");
  assert.ok(!/secrets\.|write/.test(job));
  assert.match(workflow, /needs: \[[^\]]*\boutside-scope\b[^\]]*\]/, "ci-ok waits for it");
  assert.match(workflow, /node --test [^\n]*tools\/tests\/check-outside-scope\.test\.mjs/, "CI runs this file");
});
