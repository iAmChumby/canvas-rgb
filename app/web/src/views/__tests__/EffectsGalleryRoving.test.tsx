import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The Effects gallery is one Tab stop (#723): Tab enters it once, the arrows cross the tiles,
// and the star on a tile is the pointer's shortcut, not a stop of its own.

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
      {/* The page's name lives in the status strip, so a page on its own needs a strip. */}
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
};

describe("the gallery's Tab stop", () => {
  it("is one stop for the whole grid, and a tile's star is not in it", async () => {
    const view = await mount();
    await waitFor(() =>
      expect(view.container.querySelectorAll(".effect-card-open").length).toBeGreaterThan(1),
    );
    const tiles = [...view.container.querySelectorAll<HTMLButtonElement>(".effect-card-open")];
    // One stop enters the gallery; every other tile is reached with the arrows.
    const stops = tiles.filter((tile) => tile.tabIndex === 0);
    expect(stops).toHaveLength(1);
    expect(tiles.filter((tile) => tile.tabIndex === -1)).toHaveLength(tiles.length - 1);
    // The star stays clickable, but it is out of the Tab order: the Inspector's star is the
    // keyboard's route to the same job.
    const stars = [...view.container.querySelectorAll<HTMLButtonElement>(".effect-card-fav")];
    expect(stars).toHaveLength(tiles.length);
    for (const star of stars) expect(star.tabIndex).toBe(-1);

    // A bare arrow moves the focus to the next tile, and the Tab stop goes with it.
    const first = stops[0]!;
    const next = tiles[tiles.indexOf(first) + 1]!;
    const selected = view.container.querySelector(".effect-card-open[aria-current='true']");
    act(() => first.focus());
    fireEvent.keyDown(first, { key: "ArrowRight" });
    expect(document.activeElement).toBe(next);
    expect(next.tabIndex).toBe(0);
    expect(first.tabIndex).toBe(-1);
    // Nothing opened on the way: the arrows only looked around.
    expect(view.container.querySelector(".effect-card-open[aria-current='true']")).toBe(selected);
  });
});
