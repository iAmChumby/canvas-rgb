import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PatternTile } from "@/views/effects/PatternTile";
import type { Pattern } from "@/proto/Pattern";

// The library tile of a pattern: the device drawn as its dots, in the pattern's own colours - no
// canvas thumbnail, no request. The dot count and the colours are the whole picture the tile
// claims, so they are what is checked.

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const OFF = "#000000";

/** A ring of 12 with two LEDs on, as the demo's Intake pattern is. */
function ring(): Pattern {
  const colors = Array.from({ length: 12 }, (_, i) => (i === 0 ? "#ff2d55" : i === 7 ? "#00d8ff" : OFF));
  return {
    id: "pattern:Intake",
    built_on: { led_count: 12, arrangement: "ring" },
    frames: [{ colors, hold: 0 }],
    motion: { type: "none" },
  };
}

/** A strip of `leds` LEDs, the first three on. */
function strip(leds: number): Pattern {
  const colors = Array.from({ length: leds }, (_, i) => (i < 3 ? "#ff2d55" : OFF));
  return {
    id: "pattern:Underglow",
    built_on: { led_count: leds, arrangement: "strip" },
    frames: [{ colors, hold: 0 }],
    motion: { type: "none" },
  };
}

/** The dots drawn, in LED order. */
const dots = (root: HTMLElement): SVGCircleElement[] =>
  Array.from(root.querySelectorAll("circle")) as SVGCircleElement[];

const fillOf = (dot: SVGCircleElement): string | null => dot.getAttribute("fill");

describe("a pattern tile", () => {
  it("the pattern tile draws one dot per LED in the pattern's colours", () => {
    const { container } = render(<PatternTile pattern={ring()} size="md" />);
    const drawn = dots(container);
    // One dot per LED, and the two lit LEDs are drawn in their own colours.
    expect(drawn).toHaveLength(12);
    expect(fillOf(drawn[0]!)).toBe("#ff2d55");
    expect(fillOf(drawn[7]!)).toBe("#00d8ff");
    // An LED that is off is an unlit socket: the theme's own token, never a black dot.
    expect(fillOf(drawn[1]!)).toBe("var(--led-off)");
    // The tile says what it is, for a reader who cannot see the dots.
    expect(container.querySelector('[role="img"]')?.getAttribute("aria-label")).toBe(
      "Intake, ring of 12, 2 of 12 on",
    );
  });

  it("a white LED keeps an edge, so it can be seen on a white page", () => {
    const pattern = strip(4);
    pattern.frames[0]!.colors[0] = "#ffffff";
    const { container } = render(<PatternTile pattern={pattern} size="lg" />);
    expect(dots(container)[0]!.getAttribute("stroke")).toBe("var(--line-2)");
  });

  it("a long strip keeps one dot per LED", () => {
    const { container } = render(<PatternTile pattern={strip(300)} size="md" />);
    const drawn = dots(container);
    expect(drawn).toHaveLength(300);
    expect(fillOf(drawn[2]!)).toBe("#ff2d55");
    expect(fillOf(drawn[299]!)).toBe("var(--led-off)");
  });

  it("a small preview of a very large strip draws every LED without an element for each", () => {
    // Ten such tiles as circles took over 100 ms to first paint (#943 A-285).
    const pattern = strip(4096);
    pattern.frames[0]!.colors.fill(OFF);
    pattern.frames[0]!.colors[1] = "#00d8ff";
    const { container } = render(<PatternTile pattern={pattern} size="sm" />);
    expect(dots(container)).toHaveLength(0);
    const paths = Array.from(container.querySelectorAll("path"));
    const drawn = paths.map((path) => [path.getAttribute("stroke"), path.getAttribute("d")!.split("M").length - 1]);
    // The one lit LED is there, in its own color and over the unlit ones.
    expect(drawn).toEqual([
      ["var(--led-off)", 4095],
      ["#00d8ff", 1],
    ]);
    expect(container.querySelector('[role="img"]')?.getAttribute("aria-label")).toBe(
      "Underglow, strip of 4096, 1 of 4096 on",
    );
  });

  it("a rainbow over a very large strip stays a few hundred shapes", () => {
    const pattern = strip(4096);
    pattern.frames[0]!.colors = Array.from({ length: 4096 }, (_, i) => {
      const step = Math.floor((i * 1530) / 4096);
      const [rising, falling] = [step % 255, 255 - (step % 255)];
      const rgb = [
        [255, rising, 0],
        [falling, 255, 0],
        [0, 255, rising],
        [0, falling, 255],
        [rising, 0, 255],
        [255, 0, falling],
      ][Math.floor(step / 255)]!;
      return `#${rgb.map((part) => part.toString(16).padStart(2, "0")).join("")}`;
    });
    const { container } = render(<PatternTile pattern={pattern} size="sm" />);
    const paths = Array.from(container.querySelectorAll("path"));
    expect(paths.length).toBeLessThan(300);
    expect(paths.reduce((sum, path) => sum + path.getAttribute("d")!.split("M").length - 1, 0)).toBe(4096);
  });

  it("a pattern tile makes no thumbnail request", () => {
    const fetchSpy = vi.fn(() => Promise.reject(new Error("no network in a tile")));
    vi.stubGlobal("fetch", fetchSpy);
    const { container } = render(<PatternTile pattern={ring()} size="sm" />);
    expect(fetchSpy).not.toHaveBeenCalled();
    // Not the thumbnail component and not a canvas: the dots are the picture.
    expect(container.querySelector(".thumb")).toBeNull();
    expect(container.querySelector("canvas")).toBeNull();
  });
});
