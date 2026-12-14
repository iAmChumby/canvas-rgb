import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { refreshAll } from "@/lib/store";
import { RegionNav } from "@/shell/RegionNav";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The Effects page's panes are F6 regions (#723): the gallery and the inspector are named
// landmarks, and F6 jumps past the whole tile grid to the inspector.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=complete");
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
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
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(cleanup);

const mount = async () => {
  await refreshAll();
  return render(
    <>
      <RegionNav />
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
};

describe("the Effects page's F6 regions (#723)", () => {
  it("names the gallery and the inspector, and F6 reaches the inspector in one press from the gallery", async () => {
    await mount();
    await waitFor(() =>
      expect(screen.getByRole("region", { name: "Effects gallery" })).toBeTruthy(),
    );
    const gallery = screen.getByRole("region", { name: "Effects gallery" });
    const inspector = screen.getByRole("region", { name: "Inspector" });
    expect(gallery.contains(inspector)).toBe(false);
    // The gallery comes first in the page, so F6 enters it, and the next F6 lands on the
    // inspector, not on a tile.
    fireEvent.keyDown(document.body, { key: "F6" });
    expect(document.activeElement).toBe(gallery);
    fireEvent.keyDown(gallery, { key: "F6" });
    expect(document.activeElement).toBe(inspector);
    // Shift+F6 goes back the same way.
    fireEvent.keyDown(inspector, { key: "F6", shiftKey: true });
    expect(document.activeElement).toBe(gallery);
  });
});
