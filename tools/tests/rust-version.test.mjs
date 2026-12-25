// Checks that [workspace.package].rust-version in Cargo.toml is at least as new as the highest
// rust_version required by any locked dependency, so Cargo.toml cannot drift behind Cargo.lock.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));

function parseVersion(v) {
  const parts = String(v).trim().split(".").map((p) => Number.parseInt(p, 10));
  return [parts[0] || 0, parts[1] || 0, parts[2] || 0];
}

function compareVersions(a, b) {
  const pa = parseVersion(a);
  const pb = parseVersion(b);
  for (let i = 0; i < 3; i++) {
    if (pa[i] !== pb[i]) return pa[i] - pb[i];
  }
  return 0;
}

function declaredRustVersion() {
  const toml = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8").replace(/\r\n/g, "\n");
  const section = toml.split("[workspace.package]")[1]?.split(/\n\[/)[0] ?? "";
  const match = section.match(/^rust-version\s*=\s*"([^"]+)"/m);
  assert.ok(match, "Cargo.toml [workspace.package] must declare rust-version");
  return match[1];
}

test("Cargo.toml rust-version meets every locked dependency's rust-version", () => {
  const declared = declaredRustVersion();
  const raw = execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 1 << 28,
  });
  const meta = JSON.parse(raw);
  const tooNew = [];
  for (const pkg of meta.packages) {
    if (pkg.rust_version && compareVersions(pkg.rust_version, declared) > 0) {
      tooNew.push({ name: pkg.name, version: pkg.version, rustVersion: pkg.rust_version });
    }
  }
  tooNew.sort((a, b) => compareVersions(b.rustVersion, a.rustVersion) || a.name.localeCompare(b.name));
  assert.equal(
    tooNew.length,
    0,
    `Cargo.toml declares rust-version = "${declared}", but locked dependencies require newer Rust:\n` +
      tooNew.slice(0, 10).map((p) => `  ${p.name} ${p.version}: ${p.rustVersion}`).join("\n"),
  );
});
