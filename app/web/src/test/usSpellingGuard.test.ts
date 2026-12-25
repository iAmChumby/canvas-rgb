// The words the editor shows are spelled the US way ("color", "license"). Every string and JSX
// text in the source is read; identifiers, saved keys and comments are not words on screen.

import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import ts from "typescript";
import { describe, expect, it } from "vitest";

const BRITISH = /\b\w*(colou|favouri|behaviou|neighbou|licence|centre|grey|organis|recognis|initialis|customis|catalogue|cancell(ed|ing))\w*/i;

/** The daemon's own message, which the demo repeats word for word; it lives in canvas-proto. */
const DAEMON_WORDS = [" colours; the device it was built on has "];

/** A word on screen has a space in or around it, or opens with a capital; `led-colour` has neither. */
const shown = (text: string) => (/\s/.test(text) || /^[A-Z]/.test(text)) && !DAEMON_WORDS.includes(text);

function british(source: string, file = "x.tsx"): string[] {
  const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found: string[] = [];
  const walk = (node: ts.Node) => {
    if (ts.isStringLiteralLike(node) || ts.isTemplateLiteralToken(node) || ts.isJsxText(node)) {
      if (BRITISH.test(node.text) && shown(node.text)) {
        found.push(`${file}:${tree.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${node.text.trim()}`);
      }
    }
    ts.forEachChild(node, walk);
  };
  walk(tree);
  return found;
}

const src = resolve(process.cwd(), "src");
const sources = (readdirSync(src, { recursive: true }) as string[])
  .map((f) => f.replace(/\\/g, "/"))
  // stockEffects.generated holds the daemon's shipped effect files verbatim (#929), whose
  // property keys are spelled `colour1`..`colour4` in the daemon's own files; not editor prose.
  .filter((f) => /\.tsx?$/.test(f) && f !== "lib/stockEffects.generated.ts" && !/(^|\/)(__tests__|test|proto)\/|\.test\./.test(f));

describe("US spelling on screen", () => {
  it("has no British spelling in any string the editor shows", () => {
    expect(sources.length).toBeGreaterThan(100);
    expect(sources.flatMap((f) => british(readFileSync(join(src, f), "utf8"), f))).toEqual([]);
  });
  it("reads strings, template parts and JSX text, and leaves keys and comments alone", () => {
    expect(british('const a = <p>No colour set</p>; const b = `${n} colours`; const c = "Licence";')).toHaveLength(3);
    expect(british('// colour\nconst key = "led-colour"; const boot_colour = `dpi-stage-${n}-colour`;')).toEqual([]);
  });
});
