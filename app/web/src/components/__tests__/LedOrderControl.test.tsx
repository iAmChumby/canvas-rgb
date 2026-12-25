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
