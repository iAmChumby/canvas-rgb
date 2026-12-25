import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { LedOrderControl } from "@/components/LedOrderControl";

// #468: the ring drag in the Devices row. The row's box is 76 x 36 around a 132 x 132 view, so the
// picture is letterboxed with a band each side; the pointer must be read through it.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const BOX = { left: 40, top: 12, width: 76, height: 36 };

beforeAll(() => {
  if (!("PointerEvent" in window)) {
    class PE extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
  const captured = new Set<number>();
  Element.prototype.setPointerCapture = (id: number) => void captured.add(id);
  Element.prototype.releasePointerCapture = (id: number) => void captured.delete(id);
  Element.prototype.hasPointerCapture = (id: number) => captured.has(id);
  Element.prototype.getBoundingClientRect = () =>
    ({
      ...BOX,
      right: BOX.left + BOX.width,
      bottom: BOX.top + BOX.height,
      x: BOX.left,
      y: BOX.top,
      toJSON() {},
    }) as DOMRect;
});

afterEach(cleanup);

describe("dragging the notch in the Devices row's letterboxed box", () => {
  it("lands on the LED under the pointer, for every LED of a 16 LED ring", async () => {
    const picked: number[] = [];
    const onFirstLed = vi.fn((led: number) => void picked.push(led));
    render(<LedOrderControl ledCount={16} firstLed={0} reversed={false} ring label="Fan" onFirstLed={onFirstLed} />);
    const svg = screen.getByTestId("led-order");
    // The drawn LEDs: the circles with no role (the handle is the slider).
    const leds = Array.from(svg.querySelectorAll("circle")).filter((c) => !c.getAttribute("role") && !c.closest("g"));
    expect(leds).toHaveLength(16);
    // The view is 132 x 132 in 76 x 36: scale 36 / 132, a band of (76 - 36) / 2 each side.
    const scale = 36 / 132;
    const bandX = (76 - 132 * scale) / 2;
    const notch = screen.getByTestId("first-led-notch");

    const wrong: number[] = [];
    for (let i = 0; i < leds.length; i += 1) {
      onFirstLed.mockClear();
      const cx = Number(leds[i]!.getAttribute("cx"));
      const cy = Number(leds[i]!.getAttribute("cy"));
      await act(async () => {
        fireEvent.pointerDown(notch, { pointerId: 1 });
        fireEvent.pointerMove(notch, {
          pointerId: 1,
          clientX: BOX.left + bandX + cx * scale,
          clientY: BOX.top + cy * scale,
        });
        fireEvent.pointerUp(notch, { pointerId: 1 });
      });
      const got = onFirstLed.mock.calls[0]?.[0] ?? (i === 0 ? 0 : -1);
      if (got !== i) wrong.push(i);
    }
    expect(wrong).toEqual([]);
  });
});

// #715: the redesign. The pair of keys inside the scaled picture moved out into ordinary keys, the
// marker grew a visible thumb, and the hit circle is sized from what is on screen.
describe("the LED 1 marker after the #715 redesign", () => {
  // The box this file's getBoundingClientRect gives every element: 76 x 36 around a 132 x 132 ring.
  const SCALE = Math.min(BOX.width / 132, BOX.height / 132);

  it("puts the ring thumb inside the ring, clear of its LED", () => {
    // The pattern editor's geometry: supplied dots at a 1:1 scale, LED 0 at the top of its ring.
    // The thumb sits toward the ring's center from its LED (#933, second redo), so it never
    // leaves the surface and never meets the keys in the band above it, wherever LED 1 is.
    const dots = Array.from({ length: 12 }, (_, j) => {
      const theta = ((-90 + (360 * j) / 12) * Math.PI) / 180;
      return { index: j, x: 120 + 100 * Math.cos(theta), y: 120 + 100 * Math.sin(theta), r: 10 };
    });
    render(
      <LedOrderControl ledCount={12} firstLed={0} reversed={false} ring label="Fan" width={240} height={240} dots={dots} onFirstLed={vi.fn()} />,
    );
    const led = dots[0]!;
    const thumb = screen.getByTestId("first-led-thumb");
    const notch = screen.getByTestId("first-led-notch");
    const between = Math.hypot(Number(thumb.getAttribute("cx")) - led.x, Number(thumb.getAttribute("cy")) - led.y);
    // Neither the thumb nor its hit circle covers the LED it names (#933): each clears the dot's
    // own radius as well as its own, and thumb and handle sit on each other.
    expect(between).toBeGreaterThan(Number(thumb.getAttribute("r")) + led.r);
    expect(between).toBeGreaterThan(Number(notch.getAttribute("r")) + led.r);
    expect(notch.getAttribute("cx")).toBe(thumb.getAttribute("cx"));
    expect(notch.getAttribute("cy")).toBe(thumb.getAttribute("cy"));
    // Inside the ring: the thumb is nearer the ring's center than its LED is, and the whole
    // arrow (line and head) stays inside the ring's circle too.
    const center = { x: 120, y: 120 };
    const radial = (x: number, y: number) => Math.hypot(x - center.x, y - center.y);
    expect(radial(Number(thumb.getAttribute("cx")), Number(thumb.getAttribute("cy")))).toBeLessThan(radial(led.x, led.y));
    const arrow = screen.getByTestId("led-order").querySelector("line")!;
    for (const attr of ["x1", "x2"] as const) {
      const yAttr = attr === "x1" ? "y1" : "y2";
      expect(radial(Number(arrow.getAttribute(attr)), Number(arrow.getAttribute(yAttr)))).toBeLessThan(radial(led.x, led.y));
    }
  });

  it("keeps the ring thumb inside the surface for every first LED", () => {
    const dots = Array.from({ length: 40 }, (_, j) => {
      const theta = ((-90 + (360 * j) / 40) * Math.PI) / 180;
      return { index: j, x: 120 + 100 * Math.cos(theta), y: 120 + 100 * Math.sin(theta), r: 10 };
    });
    const { rerender } = render(
      <LedOrderControl ledCount={40} firstLed={0} reversed={false} ring label="Fan" width={240} height={240} dots={dots} onFirstLed={vi.fn()} />,
    );
    const problems: string[] = [];
    for (let led = 0; led < 40; led++) {
      rerender(<LedOrderControl ledCount={40} firstLed={led} reversed={false} ring label="Fan" width={240} height={240} dots={dots} onFirstLed={vi.fn()} />);
      const thumb = screen.getByTestId("first-led-thumb");
      const notch = screen.getByTestId("first-led-notch");
      const cx = Number(thumb.getAttribute("cx"));
      const cy = Number(thumb.getAttribute("cy"));
      const hitR = Number(notch.getAttribute("r"));
      if (cx - hitR < -0.01 || cx + hitR > 240.01 || cy - hitR < -0.01 || cy + hitR > 240.01) {
        problems.push(`LED ${led + 1}: handle outside the surface`);
      }
      if (Math.hypot(cx - 120, cy - 120) >= Math.hypot(dots[led]!.x - 120, dots[led]!.y - 120)) {
        problems.push(`LED ${led + 1}: thumb not inside the ring`);
      }
    }
    expect(problems).toEqual([]);
  });

  it("stops the ring thumb at the center when the ring is too small for its clearance", () => {
    // Radius 12 against a clearance of 19: the thumb lands on the center, never past it toward
    // the far side's LEDs.
    const dots = Array.from({ length: 12 }, (_, j) => {
      const theta = ((-90 + (360 * j) / 12) * Math.PI) / 180;
      return { index: j, x: 38 + 12 * Math.cos(theta), y: 18 + 12 * Math.sin(theta), r: 5 };
    });
    render(
      <LedOrderControl ledCount={12} firstLed={6} reversed={false} ring label="Fan" width={76} height={36} dots={dots} onFirstLed={vi.fn()} />,
    );
    const thumb = screen.getByTestId("first-led-thumb");
    expect(Number(thumb.getAttribute("cx"))).toBeCloseTo(38);
    expect(Number(thumb.getAttribute("cy"))).toBeCloseTo(18);
  });

  it("puts the line thumb fully clear of its LED and on the surface", () => {
    // The pattern editor's line geometry (grid/strip) in a squeezed box: LED 0 at the left end
    // of the only row, where above and below both leave the surface — the thumb takes the side
    // that keeps the handle on the surface, still clear of its LED (#933, second redo).
    const dots = Array.from({ length: 12 }, (_, j) => ({ index: j, x: 6 + j * 6, y: 18, r: 5 }));
    render(
      <LedOrderControl ledCount={12} firstLed={0} reversed={false} ring={false} label="Strip" width={76} height={36} dots={dots} onFirstLed={vi.fn()} />,
    );
    const led = dots[0]!;
    const thumb = screen.getByTestId("first-led-thumb");
    const notch = screen.getByTestId("first-led-notch");
    const between = Math.hypot(Number(thumb.getAttribute("cx")) - led.x, Number(thumb.getAttribute("cy")) - led.y);
    expect(between).toBeGreaterThan(Number(thumb.getAttribute("r")) + led.r);
    expect(between).toBeGreaterThan(Number(notch.getAttribute("r")) + led.r);
    const hitR = Number(notch.getAttribute("r"));
    expect(Number(notch.getAttribute("cx")) - hitR).toBeGreaterThanOrEqual(0);
    expect(Number(notch.getAttribute("cx")) + hitR).toBeLessThanOrEqual(76);
    expect(Number(notch.getAttribute("cy")) - hitR).toBeGreaterThanOrEqual(0);
    expect(Number(notch.getAttribute("cy")) + hitR).toBeLessThanOrEqual(36);
  });

  it("keeps the line handle on the surface and covering no more of another LED than the old marker, for every first LED of a grid", () => {
    // A 21x6 grid on the shallow 900x600 surface and on the 1440x900 one, at a 1:1 scale (the
    // box this file mocks for every element would shrink the scale and inflate the hit circle,
    // so the surface is mocked at its real size for this case and restored after).
    const grid = (w: number, h: number) => {
      const cellW = w / 21;
      const cellH = h / 6;
      const r = Math.max(0.5, Math.min(20, Math.max(3, Math.min(cellW, cellH) * 0.32), Math.min(cellW, cellH) / 2 - 0.5));
      return Array.from({ length: 126 }, (_, j) => ({
        index: j,
        x: ((j % 21) + 0.5) * cellW,
        y: (Math.floor(j / 21) + 0.5) * cellH,
        r,
      }));
    };
    const original = Element.prototype.getBoundingClientRect;
    const problems: string[] = [];
    try {
      for (const [w, h] of [[714, 62], [980, 456]] as const) {
        Element.prototype.getBoundingClientRect = () =>
          ({ x: 0, y: 0, left: 0, top: 0, width: w, height: h, right: w, bottom: h, toJSON() {} }) as DOMRect;
        const dots = grid(w, h);
        const { rerender, unmount } = render(
          <LedOrderControl ledCount={126} firstLed={0} reversed={false} ring={false} label="Grid" width={w} height={h} dots={dots} onFirstLed={vi.fn()} />,
        );
        for (let led = 0; led < 126; led++) {
          rerender(
            <LedOrderControl ledCount={126} firstLed={led} reversed={false} ring={false} label="Grid" width={w} height={h} dots={dots} onFirstLed={vi.fn()} />,
          );
          const at = `${w}x${h} LED ${led + 1}`;
          const thumb = screen.getByTestId("first-led-thumb");
          const notch = screen.getByTestId("first-led-notch");
          const cx = Number(thumb.getAttribute("cx"));
          const cy = Number(thumb.getAttribute("cy"));
          const thumbR = Number(thumb.getAttribute("r"));
          const hitR = Number(notch.getAttribute("r"));
          const dot = dots[led]!;
          if (cx - hitR < -0.01 || cx + hitR > w + 0.01 || cy - hitR < -0.01 || cy + hitR > h + 0.01) {
            problems.push(`${at}: handle outside the surface`);
          }
          const between = Math.hypot(cx - dot.x, cy - dot.y);
          if (!(between > thumbR + dot.r && between > hitR + dot.r)) problems.push(`${at}: thumb or handle covers its own LED`);
          // Another LED covered by the thumb disc here, against the old marker's thumb disc
          // (above its LED at dot.r + 8.5, the same thumb radius): never more.
          const covers = (px: number, py: number) =>
            dots.filter((d, j) => j !== led && Math.hypot(px - d.x, py - d.y) < thumbR + d.r).length;
          if (covers(cx, cy) > covers(dot.x, dot.y - dot.r - 8.5)) problems.push(`${at}: thumb covers more of another LED than the old marker`);
        }
        unmount();
      }
    } finally {
      Element.prototype.getBoundingClientRect = original;
    }
    expect(problems.slice(0, 12)).toEqual([]);
    expect(problems).toHaveLength(0);
  });

  it("has a visible thumb ring on the marker", () => {
    render(<LedOrderControl ledCount={16} firstLed={0} reversed={false} ring label="Fan" onFirstLed={vi.fn()} />);
    const thumb = screen.getByTestId("first-led-thumb");
    expect(Number(thumb.getAttribute("r"))).toBeGreaterThan(0);
  });

  it("keeps its hit circle at least 24 CSS px across at the rendered size", () => {
    render(<LedOrderControl ledCount={16} firstLed={0} reversed={false} ring label="Fan" onFirstLed={vi.fn()} />);
    const notch = screen.getByTestId("first-led-notch");
    const hit = Number(notch.getAttribute("r")) * 2 * SCALE;
    expect(hit).toBeGreaterThanOrEqual(24);
  });

  it("shows LED 1 as a readable value, and steps it with minus and plus", () => {
    const onFirstLed = vi.fn();
    render(<LedOrderControl ledCount={16} firstLed={4} reversed={false} ring label="Fan" onFirstLed={onFirstLed} />);
    expect(screen.getByText("LED 5")).toBeTruthy();
    const notch = screen.getByTestId("first-led-notch");
    expect(notch.getAttribute("aria-valuetext")).toBe("LED 5 of 16");

    fireEvent.click(screen.getByRole("button", { name: "Move the start on one LED" }));
    expect(onFirstLed).toHaveBeenLastCalledWith(5);
    onFirstLed.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Move the start back one LED" }));
    expect(onFirstLed).toHaveBeenLastCalledWith(3);
    // Wrapping is the arrow keys' own rule: from LED 1, back goes to the last one.
    onFirstLed.mockClear();
    cleanup();
    render(<LedOrderControl ledCount={16} firstLed={0} reversed={false} ring label="Fan" onFirstLed={onFirstLed} />);
    fireEvent.click(screen.getByRole("button", { name: "Move the start back one LED" }));
    expect(onFirstLed).toHaveBeenLastCalledWith(15);
  });

  it("announces only the settled LED: the live readout waits for the release (#932 A-064)", async () => {
    // A host that holds the value, as the real callers do.
    function Host() {
      const [first, setFirst] = useState(0);
      return <LedOrderControl ledCount={16} firstLed={first} reversed={false} ring label="Fan" onFirstLed={setFirst} />;
    }
    const { container } = render(<Host />);
    const live = () => container.querySelector(".sr-only[aria-live]") as HTMLElement;
    expect(live().textContent).toBe("LED 1 of 16");

    const svg = screen.getByTestId("led-order");
    const leds = Array.from(svg.querySelectorAll("circle")).filter((c) => !c.getAttribute("role") && !c.closest("g"));
    const scale = 36 / 132;
    const bandX = (76 - 132 * scale) / 2;
    const notch = screen.getByTestId("first-led-notch");
    const target = leds[5]!;
    await act(async () => {
      fireEvent.pointerDown(notch, { pointerId: 1 });
      fireEvent.pointerMove(notch, {
        pointerId: 1,
        clientX: BOX.left + bandX + Number(target.getAttribute("cx")) * scale,
        clientY: BOX.top + Number(target.getAttribute("cy")) * scale,
      });
    });
    // The on-screen readout follows the drag; the announced value has not settled yet.
    expect(screen.getByText("LED 6")).toBeTruthy();
    expect(live().textContent).toBe("LED 1 of 16");

    await act(async () => {
      fireEvent.pointerUp(notch, { pointerId: 1 });
    });
    expect(live().textContent).toBe("LED 6 of 16");
  });

  it("offers Blink as an ordinary key, and draws no direction key in the picture", () => {
    const onIdentify = vi.fn();
    render(
      <LedOrderControl ledCount={16} firstLed={0} reversed={false} ring label="Fan" onFirstLed={vi.fn()} onIdentify={onIdentify} />,
    );
    fireEvent.click(screen.getByTestId("led-order-identify"));
    expect(onIdentify).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("led-order-direction")).toBeNull();
  });
});
