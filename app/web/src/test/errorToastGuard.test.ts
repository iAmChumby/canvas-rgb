// Class guard for #798 (cause:unclear-state): an error toast sits in the corner, away from the
// control that failed. A failure stands beside its control with `<ErrorState compact>`; a `notify()`
// that carries an error is allowed only on the list below, with why nothing is there to sit beside.
// `TOAST_ERROR_ROOT` points the scan at another copy of `src`, to show the failure before the fix.
//
// Limits: an error is known by what the call's text says (the helpers, the warn or down tone, the
// words of a conflict). A plain note with a tone held in a variable is not seen.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const ROOT = process.env.TOAST_ERROR_ROOT ?? resolve(process.cwd(), "src");

/** An Undo's own `notify(...)` inside another call: it is counted by itself, not on the outer one. */
const NESTED = /(?<![\w.])notify\((?:[^()]|\([^()]*\))*\)/g;

const CARRIES_ERROR =
  /toastText\(|messageOf\(|hintOf\(|\.message\b|String\((?:e|err|error)\b|removedMessage\(|CONFLICT_MESSAGE|["'](?:down|warn)["']/;

/** File, a piece of the call that names it, how many calls it names, and why it stays a toast. */
const ALLOWED: [string, string, number, string][] = [
  ["components/ColorField.tsx", "is not a full color code", 1, "a click outside: the picker that held the field is closing"],
  ["views/DevicesView.tsx", "Undo skipped", 4, "undo: the step is gone from the page"],
  ["views/DevicesView.tsx", 'toastText(e), "warn"', 1, "undo: the step is gone from the page"],
  ["views/EffectsView.tsx", 'message, "warn"', 1, "another window removed the preset: its chip is gone"],
  ["views/EffectsView.tsx", "toastText(e), \"down\"", 4, "undo of a delete: the effect, stack or pattern is gone"],
  ["views/EffectsView.tsx", "could not be put back", 4, "undo of a delete: the effect, stack or pattern is back, its old row is gone"],
  ["views/EffectsView.tsx", "removed.note", 1, "a deleted stack was playing and its group went dark: the panel has moved on"],
  ["views/EffectsView.tsx", "saved.startError", 1, "the code editor that saved has closed"],
  ["views/FansView.tsx", 'toastText(e), "down"', 1, "undo of a delete: the fan profile is gone"],
  ["views/DisplaysView.tsx", 'toastText(e), "down"', 1, "undo of a removed setup: the person may have left the page"],
  ["views/FanBulk.tsx", "summaryOf", 1, "the selection bar has left the page"],
  ["views/SettingsView.tsx", "CONFLICT_MESSAGE", 1, "another window's change; this one was saved"],
  ["views/effects/useSaveAndLeave.ts", "did not start", 1, "Save and leave: the builder is closing"],
  ["views/effects/useStackEdits.ts", "words", 1, "a refused layer while the inspector or list is off screen"],
  ["views/effects/useStackEdits.ts", "was not put back", 1, "undo of a delete: the row is gone and the stack is full"],
  ["lib/useInlinePlace.ts", "toastText(e, lead)", 1, "the surface closed while the request ran"],
  ["views/scenes/ScenesView.tsx", "toastText(error, lead)", 1, "live writes from any control, a finished drag included"],
  ["views/scenes/ScenesView.tsx", 'text,\n        "warn"', 1, "an offer to undo a delete; the row is gone"],
  ["views/scenes/GroupSheet.tsx", "groupGoneMessage", 1, "the group is gone"],
  ["views/scenes/MemberList.tsx", "groupGoneMessage", 1, "the group is gone"],
  ["shell/Shell.tsx", "messageOf", 3, "a command palette or keyboard action; the palette has closed"],
];

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "__tests__" || entry.name === "proto" ? [] : sources(path);
    return /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) ? [path] : [];
  });
}

/** The arguments of every `notify(` call that carries an error. */
export function errorToasts(source: string): string[] {
  const found: string[] = [];
  for (const match of source.replace(/\r\n/g, "\n").matchAll(/(?<![\w.])notify\(/g)) {
    const text = match.input;
    const from = match.index + match[0].length;
    let depth = 1;
    let end = from;
    for (; end < text.length && depth > 0; end++) {
      if (text[end] === "(") depth++;
      else if (text[end] === ")") depth--;
    }
    const args = text.slice(from, end - 1);
    if (!/^\s*text: string,/.test(args) && CARRIES_ERROR.test(args.replace(NESTED, ""))) found.push(args);
  }
  return found;
}

describe("an error is said beside its control, not in the corner (#798)", () => {
  const all = sources(ROOT).flatMap((file) =>
    errorToasts(readFileSync(file, "utf8")).map((args) => ({
      file: relative(ROOT, file).replace(/\\/g, "/"),
      args,
    })),
  );
  const listed = (file: string, args: string) => ALLOWED.find(([f, piece]) => f === file && args.includes(piece));

  it("every error toast is on the list", () => {
    const offenders = all
      .filter((c) => !listed(c.file, c.args))
      .map((c) => `${c.file}: notify(${c.args.trim().replace(/\s+/g, " ")})`);
    expect(offenders, "Say it beside the control with <ErrorState compact>, or list why nothing is there").toEqual([]);
  });

  it("the list has no spare room", () => {
    for (const [file, piece, count] of ALLOWED) {
      const hits = all.filter((c) => c.file === file && listed(c.file, c.args)?.[1] === piece);
      expect(hits.length, `${file}: ${piece}: ${hits.map((h) => h.args).join(" | ")}`).toBe(count);
    }
  });

  it("catches the shapes this replaced", () => {
    for (const bad of [
      'notify(toastText(e), "warn");',
      'notify("The report could not be copied.", "warn");',
      "notify(messageOf(e));",
      'notify(stale ? CONFLICT_MESSAGE : other, "down");',
      "notify(e.message);",
      "notify(String(e));",
      "notify(hintOf(e));",
    ]) {
      expect(errorToasts(bad), bad).toHaveLength(1);
    }
    expect(errorToasts("notify(`Deleted ${file}`);")).toEqual([]);
  });
});
