// The stack-slot helper: it folds a scene's stack reference the way the daemon's `Stacks::get`
// does (crates/canvas-daemon/src/stacks.rs), so the editor counts what the daemon will run.

import { describe, expect, it } from "vitest";
import { stackHtmlSlots, stackRef, stackSlots } from "@/lib/stackHtml";

describe("stackRef", () => {
  it("trims and folds ASCII case, as the daemon matches", () => {
    expect(stackRef("  Stack:Sunset GLOW  ")).toBe("stack:sunset glow");
  });

  it("trims Rust's whitespace set: U+0085 goes, U+FEFF stays", () => {
    // Rust's trim() drops U+0085 and keeps U+FEFF; JavaScript's trim() does the opposite.
    expect(stackRef("\u0085stack:a\u0085")).toBe("stack:a");
    expect(stackRef("\uFEFFstack:a")).toBe("\uFEFFstack:a");
  });
});

describe("stackSlots", () => {
  it("keys a stack by its id and by its name", () => {
    const slots = stackSlots([{ id: "stack:Sunset", name: "Sunset glow", html_layers: 2 }]);
    expect(stackHtmlSlots(slots, "stack:Sunset")).toBe(2);
    expect(stackHtmlSlots(slots, " sunset GLOW ")).toBe(2);
    expect(stackHtmlSlots(slots, "stack:other")).toBe(0);
  });

  it("keeps the first stack on a folded-key collision, as the daemon's find does", () => {
    // The second stack's id folds onto the first stack's name: the daemon finds the first.
    const slots = stackSlots([
      { id: "stack:X", name: "Same", html_layers: 1 },
      { id: "same", name: "Y", html_layers: 2 },
    ]);
    expect(stackHtmlSlots(slots, "same")).toBe(1);
  });
});
