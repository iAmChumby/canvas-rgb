// The area picker's desk keys (#724, A-129): Shift+Right and Shift+Down grow the rectangle,
// Shift+Left and Shift+Up shrink it, all within the desk and down to the smallest area.

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { StackAreaPicker } from "@/views/effects/StackAreaPicker";
import type { StackLayer } from "@/proto/StackLayer";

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
});

afterEach(cleanup);

const LAYER: StackLayer = {
  id: "l1",
  name: "Heat",
  effect: "solid",
  props: {},
  area: { kind: "rect", x: 16, y: 150, width: 110, height: 46 },
  blend: "normal",
  opacity: 100,
  visible: true,
};

function show(area: StackLayer["area"] = LAYER.area) {
  const onUse = vi.fn();
  render(<StackAreaPicker layer={{ ...LAYER, area }} canvas={null} devices={null} onUse={onUse} onClose={vi.fn()} />);
  const desk = screen.getByRole("img", { name: "The desk" });
  const press = (key: string, shiftKey = true) => fireEvent.keyDown(desk, { key, shiftKey });
  const use = () => {
    fireEvent.click(screen.getByRole("button", { name: "Use this area" }));
    return onUse.mock.calls.at(-1)?.[0];
  };
  return { press, use };
}

describe("the area picker's Shift+Arrow resizing", () => {
  it("Shift+Right and Shift+Down grow from the right and bottom edges", () => {
    const { press, use } = show();
    press("ArrowRight");
    press("ArrowDown");
    expect(use()).toEqual({ kind: "rect", x: 16, y: 150, width: 111, height: 47 });
  });

  it("Shift+Left and Shift+Up shrink from the right and bottom edges (#931 A-129)", () => {
    const { press, use } = show();
    press("ArrowLeft");
    press("ArrowUp");
    expect(use()).toEqual({ kind: "rect", x: 16, y: 150, width: 109, height: 45 });
  });

  it("Shift+Left and Shift+Up stop at the smallest area and never move the rectangle off the desk", () => {
    const { press, use } = show({ kind: "rect", x: 0, y: 0, width: 6, height: 6 });
    for (let i = 0; i < 10; i += 1) {
      press("ArrowLeft");
      press("ArrowUp");
    }
    expect(use()).toEqual({ kind: "rect", x: 0, y: 0, width: 4, height: 4 });
  });
});
