// The pointer hand belongs to links (#795): a key that acts takes the default arrow. This reads
// every stylesheet and fails when `cursor: pointer` is set on a rule that does not select an <a>.

import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = resolve(process.cwd(), "src");

/** `file :: selector` rules that may keep the hand. It can only shrink: a stale entry fails. */
const ALLOWED: string[] = [];

const sheets = readdirSync(SRC, { recursive: true, encoding: "utf8" })
  .filter((f) => f.endsWith(".css"))
  .map((f) => [f.replace(/\\/g, "/"), readFileSync(join(SRC, f), "utf8").replace(/\/\*[\s\S]*?\*\//g, "")] as const);

/** Every rule that sets the hand, as `file :: selector`. */
function handRules(): string[] {
  return sheets.flatMap(([file, css]) =>
    [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      .filter(([, , body]) => /cursor\s*:\s*pointer/.test(body!))
      .map(([, selector]) => `${file} :: ${selector!.trim().replace(/\s+/g, " ")}`),
  );
}

/** Every part of the selector ends on an anchor. */
const linkOnly = (rule: string) =>
  rule.split(" :: ")[1]!.split(",").every((part) => /(^|[\s>+~])a([.:[][^\s>+~]*)?$/.test(part.trim()));

describe("the pointer hand is for links only (#795)", () => {
  const found = handRules().filter((rule) => !linkOnly(rule));

  it("is on no other rule", () => {
    expect(found.filter((rule) => !ALLOWED.includes(rule))).toEqual([]);
  });

  it("has no allow-list entry that no longer needs it", () => {
    expect(ALLOWED.filter((rule) => !found.includes(rule))).toEqual([]);
  });
});
