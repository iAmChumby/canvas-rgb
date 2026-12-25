import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { Library } from "@/views/effects/Library";
import type { EffectSummary } from "@/proto/EffectSummary";

// #920 A-103: the builder library's empty line said "No effect matches that." while the list
// was still unread or had failed to read. Loading, failed and a real empty answer are three
// different states, as the chooser popover already draws them (#734).

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { retryEffects } = vi.hoisted(() => ({ retryEffects: vi.fn(async () => {}) }));

vi.mock("@/lib/store", async (importOriginal) => {
  const original = await importOriginal<typeof import("@/lib/store")>();
  return { ...original, retryEffects };
});

import { patchSnap } from "@/lib/store";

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

beforeEach(() => {
  retryEffects.mockClear();
});

afterEach(() => {
  cleanup();
  patchSnap({ effects: null, effectsError: null, patterns: null, patternsError: null });
});

const aurora: EffectSummary = {
  id: "aurora",
  name: "Aurora",
  description: "",
  needs: { screen: false, audio: false },
  favorite: false,
  kind: "canvas",
};

function library(effects: EffectSummary[] | null) {
  return render(
    <Library
      mode="rail"
      effects={effects}
      layers={[]}
      problem={null}
      onAdd={vi.fn()}
      onLiftStart={vi.fn()}
      onLiftKey={vi.fn()}
      onWriteCode={vi.fn()}
    />,
  );
}

describe("the builder library's three unknown states (#920 A-103)", () => {
  it("while the list is unread it waits, and never says nothing matches", async () => {
    patchSnap({ effects: null, effectsError: null });
    const { container } = library(null);
    expect(screen.queryByText("No effect matches that.")).toBeNull();
    expect(container.querySelector(".skeleton-line")).not.toBeNull();
    expect(await screen.findByText("Loading effects")).toBeTruthy();
    // The code tile stays: writing code needs no list.
    expect(screen.getByRole("button", { name: /New HTML effect/ })).toBeTruthy();
  });

  it("when the read failed it says so and offers the retry, which retries", () => {
    patchSnap({ effects: null, effectsError: "the daemon is away" });
    const { container } = library(null);
    expect(screen.queryByText("No effect matches that.")).toBeNull();
    expect(container.querySelector(".skeleton-line")).toBeNull();
    expect(screen.getByText("The effect list could not be read")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(retryEffects).toHaveBeenCalledTimes(1);
  });

  it("a list read and empty still says nothing matches", () => {
    patchSnap({ effects: [], effectsError: null });
    library([]);
    expect(screen.getByText("No effect matches that.")).toBeTruthy();
  });

  it("a list read with effects shows their tiles and no empty line", () => {
    patchSnap({ effects: [aurora], effectsError: null });
    library([aurora]);
    expect(screen.getByRole("button", { name: "Add Aurora" })).toBeTruthy();
    expect(screen.queryByText("No effect matches that.")).toBeNull();
  });
});
