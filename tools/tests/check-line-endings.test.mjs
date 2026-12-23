// tools/check-line-endings.mjs (#695), each case in a throwaway git repository. Bytes are written and
// read as git stores them (core.autocrlf off), and non-ASCII text is written as escapes so this file
// does not trip the check it tests.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../check-line-endings.mjs", import.meta.url));
const ZOE = "Zo\u00EB\n";
const MANGLED = "Zo\u00C3\u00AB\n";

/** A repository holding `base`, then `head` on top; returns the check's exit code and output. */
function run(t, base, head, extra = []) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "canvas-rgb-eol-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync("git", ["-c", "core.autocrlf=false", "-c", "user.name=t", "-c", "user.email=t@example.invalid", ...args], {
      cwd: dir,
      stdio: "pipe",
    })
      .toString()
      .trim();
  const commit = (files) => {
    for (const [name, content] of Object.entries(files)) {
      if (content === null) fs.rmSync(path.join(dir, name));
      else fs.writeFileSync(path.join(dir, name), content);
    }
    // Only the named files: `add -A` would re-read the others under a newly added attribute.
    if (Object.keys(files).length) git("add", "-A", "--", ...Object.keys(files));
    git("commit", "-q", "--allow-empty", "-m", "x");
    return git("rev-parse", "HEAD");
  };
  git("init", "-q");
  const from = commit(base);
  const to = [head].flat().map(commit).at(-1);
  const args = extra.includes("--pre-push") ? ["--base", from, "--pre-push", "origin", "url"] : ["--base", from];
  const input = `refs/heads/b ${to} refs/heads/b ${"0".repeat(40)}\n`;
  const result = spawnSync(process.execPath, [script, ...args], { cwd: dir, input, encoding: "utf8" });
  return { code: result.status, out: result.stdout + result.stderr };
}

function fails(t, base, head, expected) {
  const { code, out } = run(t, base, head);
  assert.equal(code, 1, out);
  assert.match(out, expected);
}

function passes(t, base, head) {
  const { code, out } = run(t, base, head);
  assert.equal(code, 0, out);
  assert.match(out, / 0 findings/);
}

test("a clean change passes", (t) => passes(t, { "a.rs": "one\n" }, { "a.rs": "one\ntwo\n", "b.rs": ZOE }));

test("a new file committed with CRLF fails", (t) => fails(t, {}, { "storage.rs": "one\r\n" }, /storage\.rs: 1 CRLF/));

test("an LF file that gains a CRLF line fails", (t) =>
  fails(t, { a: "one\n" }, { a: "one\ntwo\r\n" }, /base version is LF/));

test("a CRLF file that gains an LF line fails, and one that stays CRLF passes", (t) => {
  fails(t, { a: "one\r\n" }, { a: "one\r\ntwo\n" }, /base version is CRLF/);
  passes(t, { a: "one\r\n" }, { a: "one\r\ntwo\r\n" });
});

test("a change that is only line endings fails", (t) =>
  fails(t, { a: "one\r\ntwo\r\n" }, { a: "one\ntwo\n" }, /only line endings/));

test("a hunk that only changes line endings fails beside a real change", (t) =>
  fails(t, { a: "a\r\nb\nc\nd\ne\n" }, { a: "a\nb\nc\nd\nE\n" }, /line 1: a hunk changes only line endings/));

test("a carriage return without a line feed fails", (t) =>
  fails(t, { "doc.md": "one\ntwo\n" }, { "doc.md": "one\rtwo\nthree\n" }, /carriage returns without/));

test(".gitattributes decides: eol=crlf is still stored with LF, -text keeps its bytes", (t) => {
  const attrs = "*.bat text eol=crlf\n";
  // Committed before the attribute, so git add could not normalise it.
  fails(t, {}, [{ "run.bat": "@echo\r\n" }, { ".gitattributes": attrs }], /git store this file with LF/);
  passes(t, { ".gitattributes": attrs }, { "run.bat": "@echo\n" });
  // -text: a signed fixture may hold CRLF.
  passes(t, { ".gitattributes": "*.sig -text\n" }, { "a.sig": "one\r\n" });
});

test("invalid UTF-8 fails", (t) => fails(t, {}, { a: Buffer.from([0x5a, 0xeb, 0x0a]) }, /not valid UTF-8/));

test("double-encoded UTF-8 fails, naming the line", (t) => {
  fails(t, { a: ZOE }, { a: MANGLED }, /a: line 1: double-encoded/);
  fails(t, {}, { a: "it\u00E2\u20AC\u2122s\n" }, /double-encoded/);
});

test("a sequence the base version already had passes", (t) =>
  passes(t, { a: MANGLED }, { a: `${MANGLED}more\n` }));

test("binary files are skipped", (t) => passes(t, {}, { "a.png": Buffer.from([0x89, 0, 0x0d, 0x0a, 0xff]) }));

test("--pre-push reads the pushed refs from git's lines", (t) => {
  const { code, out } = run(t, {}, { a: "one\r\n" }, ["--pre-push"]);
  assert.equal(code, 1, out);
  assert.match(out, /a: 1 CRLF/);
});

test("a NUL byte in a source file fails, wherever it stands, and in an image it passes", (t) => {
  // git takes such a file for binary and shows no diff of it.
  fails(t, {}, { "a.tsx": `${"x\n".repeat(5000)}join("\u0000");\n` }, /a\.tsx: a NUL byte on line 5001/);
  passes(t, {}, { "a.png": Buffer.from([137, 80, 0, 0]) });
});
