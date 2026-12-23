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

/** Where TSX sets the hand inline, as `file :: the text`. */
function inlineHands(): string[] {
  return readdirSync(SRC, { recursive: true, encoding: "utf8" })
    .filter((f) => f.endsWith(".tsx") && !f.includes("__tests__"))
    .flatMap((f) =>
      [...readFileSync(join(SRC, f), "utf8").matchAll(/cursor\b\s*[:=]\s*["'`][^"'`\n]*\bpointer\b/g)].map(
        (m) => `${f.replace(/\\/g, "/")} :: ${m[0]}`,
      ),
    );
}

/** Every rule that sets the hand, as `file :: selector`. */
function handRules(): string[] {
  return sheets.flatMap(([file, css]) =>
    [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      // Also after a picture's fallback list: `cursor: url(x), pointer`.
      .filter(([, , body]) => /cursor\s*:[^;]*\bpointer\b/.test(body!))
      .map(([, selector]) => `${file} :: ${selector!.trim().replace(/\s+/g, " ")}`),
  );
}

/** Every part of the selector ends on an anchor, or on something that says it is a link. */
const linkOnly = (rule: string) =>
  rule.split(" :: ")[1]!.split(",").every((part) => /((^|[\s>+~])a([.:[][^\s>+~]*)?|\[role="?link"?\][^\s>+~]*)$/.test(part.trim()));

describe("the pointer hand is for links only (#795)", () => {
  const found = handRules().filter((rule) => !linkOnly(rule));

  it("is on no other rule", () => {
    expect(found.filter((rule) => !ALLOWED.includes(rule))).toEqual([]);
  });

  it("is set inline on nothing", () => {
    expect(inlineHands()).toEqual([]);
  });

  it("has no allow-list entry that no longer needs it", () => {
    expect(ALLOWED.filter((rule) => !found.includes(rule))).toEqual([]);
  });
});
