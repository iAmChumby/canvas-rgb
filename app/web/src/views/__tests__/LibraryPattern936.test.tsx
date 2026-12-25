import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Library } from "@/views/effects/Library";
import { Thumb } from "@/components/Thumb";
import { patchSnap } from "@/lib/store";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { Pattern } from "@/proto/Pattern";

// #936 A-010: a saved pattern in the stack builder's library draws its own dots, as the scene
// picker draws them. It never goes through the canvas thumbnail, which answers null for a
// pattern by design and used to leave every pattern tile saying "Could not load".

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
});

afterEach(() => {
  cleanup();
  patchSnap({ patterns: null, patternsError: null });
});

const patternEffect: EffectSummary = {
  id: "pattern:Intake",
  name: "Intake",
  description: "A saved pattern",
  needs: { screen: false, audio: false },
  favorite: false,
  kind: "pattern",
  built_on: { led_count: 12, arrangement: "ring" },
};

const intake: Pattern = {
  id: "pattern:Intake",
  built_on: { led_count: 12, arrangement: "ring" },
  frames: [
    {
      colors: Array.from({ length: 12 }, (_, i) => (i === 0 ? "#ff2d55" : i === 7 ? "#00d8ff" : "#000000")),
      hold: 0,
    },
  ],
  motion: { type: "none" },
};

function library() {
  return render(
    <Library
      mode="rail"
      effects={[patternEffect]}
      layers={[]}
      problem={null}
      onAdd={vi.fn()}
      onLiftStart={vi.fn()}
      onLiftKey={vi.fn()}
      onWriteCode={vi.fn()}
    />,
  );
}

const tile = () => screen.getByRole("button", { name: "Add Intake" });

describe("a pattern tile in the stack builder library (#936 A-010)", () => {
  it("draws the pattern's dots in their colours, not a failed thumbnail", async () => {
    patchSnap({ patterns: [intake], patternsError: null });
    const { container } = library();
    await screen.findByRole("img", { name: /Intake, ring of 12, 2 of 12 on/ });
    const fills = [...tile().querySelectorAll("circle")].map((c) => c.getAttribute("fill"));
    expect(fills).toContain("#ff2d55");
    expect(fills).toContain("#00d8ff");
    expect(tile().textContent).not.toContain("Could not load");
    expect(container.querySelector("[data-failed]")).toBeNull();
  });

  it("while the patterns are still loading it shows the LED mark, never the failed face", async () => {
    patchSnap({ patterns: null, patternsError: null });
    library();
    // Let any thumbnail answer land: the tile must not settle into the failed state.
    await act(async () => {});
    expect(tile().querySelector("[data-failed]")).toBeNull();
    expect(tile().textContent).not.toContain("Could not load");
    expect(tile().querySelector("svg")).toBeTruthy();
  });

  // The sibling sites that hand a pattern id to Thumb itself (the layer inspector's head, the
  // stack builder's chooser rows and drag ghost) get the same dots from Thumb, so no Thumb
  // tile anywhere says "Could not load" for a pattern.
  it("Thumb itself draws a pattern's dots for a pattern id, never the failed face", async () => {
    patchSnap({ patterns: [intake], patternsError: null });
    const { container } = render(<Thumb id="pattern:Intake" size="sm" label="Intake" />);
    await screen.findByRole("img", { name: /Intake, ring of 12, 2 of 12 on/ });
    expect(container.querySelector("[data-failed]")).toBeNull();
    expect(container.textContent).not.toContain("Could not load");
  });
});
