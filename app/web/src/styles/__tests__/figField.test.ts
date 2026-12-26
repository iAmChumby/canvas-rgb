// The readout's size (#257 phase 4, fix pass 1). jsdom does no layout, so this reads the
// stylesheet: the desktop rule keeps its own size. (The 44px touch size at phone width went
// away with the phone layout, #934.)

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(process.cwd(), "src/styles/app.css"), "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/\/\*[\s\S]*?\*\//g, "");

/** The body of the first top-level rule whose selector is exactly `.fig-field`. */
function desktopRule(): string | null {
  return /\n\.fig-field \{([^}]*)\}/.exec(css)?.[1] ?? null;
}

describe(".fig-field size", () => {
  it("keeps the desktop rule's own size", () => {
    const base = desktopRule();
    expect(base).not.toBeNull();
    expect(base).not.toMatch(/min-height/);
    expect(base).toMatch(/padding:\s*var\(--s05\) var\(--s15\)/);
  });
});
