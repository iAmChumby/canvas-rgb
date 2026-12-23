// Fails a change that damages bytes a diff does not show well (#695): line endings that differ from
// .gitattributes or from the file's base version, a change that is only line endings, a text file that
// is not valid UTF-8, double-encoded UTF-8 that the base version did not have, and a NUL byte in a
// source file.
//
// It reads committed git blobs only. The working tree is never read: with core.autocrlf on Windows its
// line endings say nothing about what is committed.
//
//   node tools/check-line-endings.mjs [--base <ref>] [--head <ref>]   the changes since the merge base
//   node tools/check-line-endings.mjs --pre-push                     the refs git hands a pre-push hook
//
// --base defaults to origin/main, --head to HEAD. Binary files (a NUL byte, or `binary` in
// .gitattributes) other than source files, symlinks and submodules are skipped. Exit code 1 when
// something is found.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const git = (args, input) =>
  execFileSync("git", args, { input, maxBuffer: 1 << 28, stdio: ["pipe", "pipe", "pipe"] });
const text = (args) => git(args).toString("utf8").trim();

// A UTF-8 byte pair read as Windows-1252 and saved again as UTF-8: a lead byte (shown as U+00C2 or
// U+00C3) followed by what a continuation byte turns into, the start of a mangled quote or dash, or a
// mangled replacement character or emoji. Written as escapes so this file does not contain them.
const CONTINUATION =
  "\\u0080-\\u00BF\\u20AC\\u201A\\u0192\\u201E\\u2026\\u2020\\u2021\\u02C6\\u2030\\u0160\\u2039\\u0152\\u017D" +
  "\\u2018\\u2019\\u201C\\u201D\\u2022\\u2013\\u2014\\u02DC\\u2122\\u0161\\u203A\\u0153\\u017E\\u0178";
const DOUBLE_ENCODED = new RegExp(
  `[\\u00C2\\u00C3][${CONTINUATION}]|\\u00E2\\u20AC|\\u00EF\\u00BF\\u00BD|\\u00F0\\u0178`,
  "g",
);

const count = (s, re) => (s.match(re) ?? []).length;
const endings = (s) => ({
  crlf: count(s, /\r\n/g),
  lf: count(s, /(?<!\r)\n/g),
  cr: count(s, /\r(?!\n)/g),
});
const isBinary = (bytes) => bytes.subarray(0, 8000).includes(0);
// Files that are text by their name: a raw NUL byte in one makes git hide its diff.
const SOURCE = /\.(rs|ts|tsx|js|jsx|mjs|cjs|css|html|json|toml|ya?ml|md|ps1|py|sh|txt)$/;
const blob = (sha) => git(["cat-file", "blob", sha]);

/** `text`, `eol` and `diff` as .gitattributes at `head` sets them, per path. */
function attributes(head, paths) {
  const out = new Map(paths.map((p) => [p, {}]));
  if (!paths.length) return out;
  const fields = git(["check-attr", `--source=${head}`, "--stdin", "-z", "text", "eol", "diff"], paths.join("\0") + "\0")
    .toString("utf8")
    .split("\0");
  for (let i = 0; i + 2 < fields.length; i += 3) out.get(fields[i])[fields[i + 1]] = fields[i + 2];
  return out;
}

/** The files a range adds or changes: { path, oldSha (null when new), newSha }. */
function changedFiles(base, head) {
  const fields = git(["diff", "--raw", "-z", "-M", "--no-abbrev", base, head]).toString("utf8").split("\0");
  const files = [];
  for (let i = 0; i < fields.length && fields[i].startsWith(":"); ) {
    const [, , newMode, oldSha, newSha, status] = fields[i++].slice(1).match(/^(\d+) (\d+) (\w+) (\w+) (\w+)/);
    const renamed = status[0] === "R" || status[0] === "C";
    if (renamed) i++;
    const path = fields[i++];
    // Deleted files, symlinks and submodules have no text of their own to judge.
    if (status === "D" || !newMode.startsWith("100")) continue;
    files.push({ path, oldSha: /^0+$/.test(oldSha) ? null : oldSha, newSha });
  }
  return files;
}

/** A hunk whose removed and added lines are the same apart from their carriage returns. */
function endingOnlyHunk(oldSha, newSha) {
  const diff = git(["diff", "-U0", "--text", "--no-ext-diff", "--no-textconv", oldSha, newSha]).toString("latin1");
  for (const hunk of diff.split(/^@@ /m).slice(1)) {
    const [header, ...lines] = hunk.split("\n");
    const removed = lines.filter((l) => l.startsWith("-")).map((l) => l.slice(1));
    const added = lines.filter((l) => l.startsWith("+")).map((l) => l.slice(1));
    const bare = (list) => list.map((l) => l.replace(/\r/g, "")).join("\n");
    if (removed.length && removed.length === added.length && bare(removed) === bare(added) && removed.join("\n") !== added.join("\n"))
      return Number(header.match(/\+(\d+)/)[1]);
  }
  return 0;
}

function judge({ path, oldSha, newSha }, attr) {
  if (oldSha === newSha) return [];
  const bytes = blob(newSha);
  if (attr.diff === "unset") return [];
  const nul = SOURCE.test(path) ? bytes.indexOf(0) : -1;
  if (nul >= 0) {
    const line = bytes.subarray(0, nul).toString("latin1").split("\n").length;
    return [`${path}: a NUL byte on line ${line}; write it as an escape, or git hides the file's diff`];
  }
  if (isBinary(bytes)) return [];
  const oldBytes = oldSha ? blob(oldSha) : null;
  const found = [];
  const now = bytes.toString("latin1");
  const before = oldBytes && !isBinary(oldBytes) ? oldBytes.toString("latin1") : null;

  // git stores a file that has `text` or `eol` set with LF, whatever it is checked out as. `-text`
  // keeps the bytes as they are, so only the base version can say what they should be.
  const normalised = attr.text !== "unset" && (["set", "auto"].includes(attr.text) || ["lf", "crlf"].includes(attr.eol));
  const is = endings(now);
  const was = before === null ? null : endings(before);
  if (normalised) {
    if (is.crlf) found.push(`${is.crlf} CRLF line endings; .gitattributes makes git store this file with LF`);
  } else if (attr.text !== "unset" || was) {
    const style = !was || (!was.crlf && !was.lf) ? "new" : was.crlf && was.lf ? "mixed" : was.crlf ? "CRLF" : "LF";
    if ((style === "LF" || style === "new") && is.crlf)
      found.push(`${is.crlf} CRLF line endings; ${style === "new" ? "a new file is committed with LF" : "the base version is LF"}`);
    if (style === "CRLF" && is.lf) found.push(`${is.lf} LF line endings; the base version is CRLF`);
  }
  if (is.cr > (was?.cr ?? 0)) found.push(`${is.cr - (was?.cr ?? 0)} new carriage returns without a line feed`);

  if (before !== null) {
    const unify = (s) => s.replace(/\r\n?/g, "\n");
    if (unify(before) === unify(now)) found.push("the change is only line endings");
    else {
      const line = endingOnlyHunk(oldSha, newSha);
      if (line) found.push(`line ${line}: a hunk changes only line endings`);
    }
  }

  let decoded;
  try {
    decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    found.push("not valid UTF-8");
    return found.map((f) => `${path}: ${f}`);
  }
  const oldText = oldBytes ? oldBytes.toString("utf8") : "";
  if (count(decoded, DOUBLE_ENCODED) > count(oldText, DOUBLE_ENCODED)) {
    const had = new Set(oldText.split("\n"));
    const line = decoded.split("\n").findIndex((l) => !had.has(l) && l.search(DOUBLE_ENCODED) >= 0);
    found.push(`line ${line + 1}: double-encoded UTF-8 (text read as Windows-1252 and saved as UTF-8 again)`);
  }
  return found.map((f) => `${path}: ${f}`);
}

export function check(base, head) {
  const from = text(["merge-base", base, head]);
  const files = changedFiles(from, head);
  const attrs = attributes(head, files.map((f) => f.path));
  return { files: files.length, findings: files.flatMap((f) => judge(f, attrs.get(f.path))) };
}

function main(argv) {
  let base = "origin/main";
  let heads = ["HEAD"];
  let prePush = false;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--base") base = argv[++i];
    else if (argv[i] === "--head") heads = [argv[++i]];
    else if (argv[i] === "--pre-push") prePush = true;
    else if (!prePush) throw new Error(`unknown argument: ${argv[i]}`); // git adds the remote's name and URL
  }
  if (prePush) {
    // One line per ref: <local ref> <local sha> <remote ref> <remote sha>. A zero sha is a deletion.
    heads = readFileSync(0, "utf8")
      .split("\n")
      .map((l) => l.split(" ")[1])
      .filter((sha) => sha && !/^0+$/.test(sha));
  }
  let bad = 0;
  for (const head of heads) {
    const { files, findings } = check(base, head);
    for (const finding of findings) console.log(finding);
    bad += findings.length;
    console.log(`check-line-endings: ${files} changed files in ${base}...${head.slice(0, 12)}, ${findings.length} findings`);
  }
  return bad ? 1 : 0;
}

if (process.argv[1]?.endsWith("check-line-endings.mjs")) process.exitCode = main(process.argv.slice(2));
