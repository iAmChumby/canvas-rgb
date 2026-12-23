// A tile whose picture has not arrived must look like waiting, not like a tile with no picture:
// the wait has its own face (a sweep and a word), and the broken glyph is kept for a fetch that
// failed (ST-1, #716).

import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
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
      thumbQueued: () => false, onThumbQueue: () => () => undefined, loadThumb: () =>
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

describe("what a tile says, and the frame it holds", () => {
  const mock = (queued: boolean, answer: Promise<unknown>) =>
    vi.doMock("@/lib/thumbs", () => ({ thumbQueued: () => queued, onThumbQueue: () => () => undefined, loadThumb: () => answer }));
  const tile = async () => {
    const { Thumb } = await import("@/components/Thumb");
    render(<Thumb id="x" label="Comet" />);
    return screen.getByRole("img");
  };

  it("tells a request not sent yet from a sent one, and says when the wait is long", async () => {
    mock(true, new Promise(() => {}));
    const img = await tile();
    advance(LOAD_DELAY_MS);
    expect(screen.getByText("Waiting")).toBeTruthy();
    expect(img.getAttribute("aria-label")).toBe("Comet preview, waiting");
    advance(10_000);
    expect(screen.getByText("Still waiting")).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("says in words and in its name that a picture will not come", async () => {
    vi.useRealTimers();
    mock(false, Promise.resolve(null));
    const img = await tile();
    await waitFor(() => expect(screen.getByText("Could not load")).toBeTruthy());
    expect(img.getAttribute("aria-label")).toBe("Comet preview, could not load");
    vi.useFakeTimers();
  });

  // Two 2x1 frames: black, then lit in two colours.
  const loop = (second: number[]) => ({ w: 2, h: 1, frames: 2, data: new Uint8Array([0, 0, 0, 0, 0, 0, ...second]) });
  const painted = async (thumb: ReturnType<typeof loop>) => {
    vi.useRealTimers();
    const out: number[][] = [];
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      createImageData: (w: number, h: number) => ({ data: new Uint8ClampedArray(w * h * 4) }),
      putImageData: (img: ImageData) => void out.push([...img.data]),
    } as unknown as CanvasRenderingContext2D);
    mock(false, Promise.resolve(thumb));
    const img = await tile();
    await waitFor(() => expect(out.length).toBeGreaterThan(0));
    vi.useFakeTimers();
    return { img, out };
  };

  it("draws a fuller frame than a black first one", async () => {
    const { img, out } = await painted(loop([200, 0, 0, 0, 0, 200]));
    expect(out.at(-1)).toEqual([200, 0, 0, 255, 0, 0, 200, 255]);
    expect(img.getAttribute("aria-label")).toBe("Comet preview");
  });

  it("marks a picture that is dark all the way round", async () => {
    const { img } = await painted(loop([0, 0, 0, 0, 0, 0]));
    expect(screen.getByText("Dark")).toBeTruthy();
    expect(img.getAttribute("aria-label")).toBe("Comet preview, dark");
  });
});
