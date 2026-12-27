// Keeps a pull request from a fork to hardware support (#1134). CI runs the base branch's copy of
// this file, never the pull request's, and it reads the pull request as git objects only: nothing of
// it is checked out or run. It takes git's own list, so there is no page limit, and modes, symlinks
// and submodules are visible. Anything it cannot read fails.
//
//   BASE_SHA=<commit> HEAD_SHA=<commit> PR_NUMBER=<n> node tools/check-outside-scope.mjs
import { execFileSync } from "node:child_process";

/** What a pull request from a fork may touch. Case counts. */
const ALLOWED = [
  /^crates\/canvas-adapters\//,
  /^crates\/canvas-proto\/src\/fan_boards\.rs$/,
  /^app\/web\/src\/lib\/(supportedDevices|fanBoards)\.ts$/,
  /^docs\/(adapters|thanks)\.md$/,
  /^docs\/protocols\//,
  /^NOTICE$/,
  /^changelog\.d\//,
];

/** Files that change what a build does, so they stay outside wherever they are. Case does not count:
 * on Windows cargo reads cargo.toml as Cargo.toml. */
const BUILD_FILES = /(^|\/)(cargo\.(toml|lock)|rust-toolchain(\.toml)?)$|^crates\/canvas-adapters\/build\.rs$/i;

/** A path made of plain names: no `..`, no dot file, no trailing dot (Windows drops it), no spaces,
 * quotes, colons, control characters or anything outside ASCII. */
const PLAIN = /^(?!\.)[A-Za-z0-9_.+-]*[A-Za-z0-9_+-](\/(?!\.)[A-Za-z0-9_.+-]*[A-Za-z0-9_+-])*$/;

/** A name from the pull request, safe to print: it cannot start a line or form `::` or `##[`, so the
 * runner never reads it as a workflow command. */
const shown = (name) => name.replace(/[^A-Za-z0-9_.+/-]/g, (c) => `\\u{${c.codePointAt(0).toString(16)}}`);

const git = (...args) =>
  execFileSync("git", ["--no-replace-objects", ...args], { maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "pipe"] }).toString("utf8");

/** Why one change is not allowed, or null. */
function refusal({ oldMode, newMode, path }) {
  if (!PLAIN.test(path)) return "the name has `..`, a leading or trailing dot, or a character that is not allowed";
  if (BUILD_FILES.test(path)) return "it changes what the build does";
  if (!ALLOWED.some((re) => re.test(path))) return "not part of hardware support";
  for (const mode of [oldMode, newMode]) {
    if (mode === "120000") return "a symlink";
    if (mode === "160000") return "a submodule";
  }
  if (newMode !== "000000" && newMode !== "100644" && newMode !== oldMode) return "the file mode changes";
  return null;
}

/** Every file that differs between two commits, both sides of a rename included. */
function changes(from, to) {
  const fields = git("diff", "--raw", "-z", "--no-renames", "--no-abbrev", "--ignore-submodules=none", from, to).split("\0");
  const out = [];
  for (let i = 0; i + 1 < fields.length; i += 2) {
    const [, oldMode, newMode] = fields[i].match(/^:(\d{6}) (\d{6}) /);
    out.push({ oldMode, newMode, path: fields[i + 1] });
  }
  return out;
}

function check() {
  const { BASE_SHA = "", HEAD_SHA = "", PR_NUMBER = "" } = process.env;
  if (![BASE_SHA, HEAD_SHA].every((sha) => /^[0-9a-f]{40}$/.test(sha)) || !/^[1-9]\d*$/.test(PR_NUMBER))
    throw new Error("BASE_SHA, HEAD_SHA or PR_NUMBER is missing or malformed");
  // The pull request's commits, as objects only. fsck refuses a tree git itself calls broken.
  git("-c", "fetch.fsckObjects=true", "fetch", "--quiet", "--no-tags", "--no-recurse-submodules", "origin", `refs/pull/${PR_NUMBER}/head`);
  // Every merge base, not the one a three-dot diff would pick: with two, one of them can hide a
  // change the merge would still make.
  const bases = git("merge-base", "--all", BASE_SHA, HEAD_SHA).split("\n").filter(Boolean);
  if (!bases.length) throw new Error("the pull request shares no history with its base branch");

  const touched = new Set();
  const refused = new Map();
  for (const base of bases) {
    for (const change of changes(base, HEAD_SHA)) {
      touched.add(change.path);
      const why = refusal(change);
      if (why) refused.set(change.path, why);
    }
  }
  if (!touched.size) throw new Error("no changed files were found, so nothing was checked");

  if (refused.size) {
    console.log(`outside-scope: ${refused.size} of ${touched.size} changed files are outside hardware support:`);
    for (const [path, why] of refused) console.log(`  ${shown(path)}  (${why})`);
    console.log("Pull requests are open for drivers and board entries only (CONTRIBUTING.md).");
    console.log("For anything else, open an issue or a discussion.");
    process.exitCode = 1;
    return;
  }
  console.log(`outside-scope: all ${touched.size} changed files are part of hardware support.`);
  for (const path of touched)
    if (path.startsWith("crates/canvas-adapters/examples/"))
      console.log(`A reviewer must read ${shown(path)} before anyone runs it: a probe talks to real hardware.`);
}

try {
  check();
} catch (error) {
  // git's messages can quote names from the pull request.
  console.log(`outside-scope: could not check this pull request: ${shown(String(error.stderr || error.message)).slice(0, 2000)}`);
  process.exitCode = 1;
}
