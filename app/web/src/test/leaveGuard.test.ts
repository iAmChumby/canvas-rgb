// @vitest-environment node
// Class guard for #473 (flow F8): a screen that holds edits until its Save key must register the
// leave guard, or a rail link, the palette, Back and closing the window drop them without asking
// (Displays and Peripherals did). A file under `views`, `shell` or `components` that keeps a draft
// or a dirty flag by one of the names below must call a guard, or be listed here with why leaving
// cannot lose its work. A screen that holds its edits under another name is not seen.

import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = process.env.LEAVE_GUARD_ROOT ?? fileURLToPath(new URL("..", import.meta.url));

const HOLDS = /\bconst dirty\b|\bset(Draft|StagedBy|Dirty)\b/;
const GUARDS = /\b(useUnsavedPage|useSaveAndLeave|useLeaveGuard|setNavigationGuard)\(/;

const EXEMPT: Record<string, string> = {
  "views/effects/useDragSession.ts": "part of the stack builder, which is guarded",
  "views/effects/useMaskDrop.ts": "part of the stack builder, which is guarded",
  "views/effects/usePresets.ts": "a preset is saved by the key that makes it",
  "views/effects/useStackEdits.ts": "part of the stack builder, which is guarded",
  "views/effects/useStackHistory.ts": "part of the stack builder, which is guarded",
  "views/patterns/useLightOrder.ts": "part of the pattern editor, which is guarded",
  "shell/RailDeck.tsx": "the brightness slider writes as it is let go",
  "components/ColorPicker.tsx": "a field's typed text, committed as the field is left",
  "components/FigureField.tsx": "a field's typed text, committed as the field is left",
  "components/NumberField.tsx": "a field's typed text, committed as the field is left",
};

function sources(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name !== "__tests__") out.push(...sources(path));
    } else if (/\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name)) {
      out.push(path);
    }
  }
  return out;
}

const holders = ["views", "shell", "components"]
  .flatMap((dir) => sources(join(ROOT, dir)))
  .filter((path) => HOLDS.test(readFileSync(path, "utf8")))
  .map((path) => relative(ROOT, path).replaceAll("\\", "/"));

describe("a screen with unsaved edits asks before it is left (#473)", () => {
  it("every holder of a draft registers the guard, or says why it need not", () => {
    const bare = holders.filter((file) => !EXEMPT[file] && !GUARDS.test(readFileSync(join(ROOT, file), "utf8")));
    expect(bare).toEqual([]);
  });

  it("the scan sees the guarded screens", () => {
    expect(holders).toEqual(expect.arrayContaining(["views/DisplaysView.tsx", "views/PeripheralsView.tsx"]));
  });
});
