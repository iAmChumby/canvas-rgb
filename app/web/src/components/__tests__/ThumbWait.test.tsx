// A tile whose picture has not arrived must look like waiting, not like a tile with no picture:
// the wait has its own face (a sweep and a word), and the broken glyph is kept for a fetch that
// failed (ST-1, #716).

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LOAD_DELAY_MS } from "@/lib/loadDelay";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetModules();
  window.IntersectionObserver ??= class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
    takeRecords(): IntersectionObserverEntry[] {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
  window.matchMedia ??= ((query: string) =>
    ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.doUnmock("@/lib/thumbs");
  vi.resetModules();
});

const advance = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

describe("a thumbnail still on its way", () => {
  it("says it is loading, then hands over to the no-picture glyph when the fetch fails", async () => {
    let answer: (thumb: null) => void = () => {};
    vi.doMock("@/lib/thumbs", () => ({
      loadThumb: () =>
        new Promise<null>((resolve) => {
          answer = resolve;
        }),
      blit: () => undefined,
    }));
    const { Thumb } = await import("@/components/Thumb");
    const { container } = render(<Thumb id="x" label="Comet" />);

    const tile = container.querySelector(".thumb") as HTMLElement;
    expect(tile.getAttribute("aria-busy")).toBe("true");
    // A fast answer shows no placeholder: the wait appears on the shared delay.
    expect(screen.queryByText("Loading")).toBeNull();
    advance(LOAD_DELAY_MS);
    expect(screen.getByText("Loading")).toBeTruthy();

    await act(async () => answer(null));

    // The wait is over and the tile is a still "no picture" one: the glyph now means failed.
    expect(container.querySelector(".thumb-none")).not.toBeNull();
    expect(screen.queryByText("Loading")).toBeNull();
    expect(tile.getAttribute("aria-busy")).toBeNull();
  });
});
