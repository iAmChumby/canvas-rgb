import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { FrameStrip } from "@/views/patterns/FrameStrip";
import type { BuiltOn } from "@/proto/BuiltOn";
import type { Frame } from "@/proto/Frame";

// #936 A-299: a frame thumbnail samples a large device, and the sample includes the last LED,
// as it includes the first. A step that keeps only indices divisible by the step drops it
// whenever the count does not line up (200 LEDs, step 3: index 199 never divides).

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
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
});

afterEach(cleanup);

const builtOn: BuiltOn = { led_count: 200, arrangement: "strip" };

/** One frame of 200, dark except the first and last LEDs. */
const frame: Frame = {
  colors: Array.from({ length: 200 }, (_, i) => (i === 0 || i === 199 ? "#ff0000" : "#000000")),
  hold: 100,
};

describe("a frame thumbnail on a large device (#936 A-299)", () => {
  it("shows the last LED's colour, as it shows the first", () => {
    const { container } = render(
      <FrameStrip
        builtOn={builtOn}
        frames={[frame]}
        selected={0}
        loop={false}
        fps={null}
        playing={false}
        cannotPlay={null}
        onSelect={vi.fn()}
        onAdd={vi.fn()}
        onDuplicate={vi.fn()}
        onDelete={vi.fn()}
        onMove={vi.fn()}
        onHold={vi.fn()}
        onTransition={vi.fn()}
        onLoop={vi.fn()}
        onFps={vi.fn()}
        onPlay={vi.fn()}
      />,
    );
    const fills = [...container.querySelectorAll("circle")].map((c) => (c.getAttribute("fill") ?? "").toLowerCase());
    // Both lit ends of the strip are in the sample: two red dots, first LED and last alike.
    expect(fills.filter((f) => f === "#ff0000")).toHaveLength(2);
  });
});
