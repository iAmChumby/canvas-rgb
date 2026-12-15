// The area picker's foot keys under Alt (#796, AK-25): U uses the area, C cancels, the letters
// underline while Alt is held, and the same press inside a rectangle number field does not fire.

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

function show() {
  const onUse = vi.fn();
  const onClose = vi.fn();
  render(<StackAreaPicker layer={LAYER} canvas={null} devices={null} onUse={onUse} onClose={onClose} />);
  return { onUse, onClose };
}

describe("the area picker's access keys (#796)", () => {
  it("Alt+U uses this area and Alt+C cancels, the same actions as the clicks", () => {
    const { onUse, onClose } = show();
    fireEvent.keyDown(window, { key: "u", altKey: true });
    expect(onUse).toHaveBeenCalledWith({ kind: "rect", x: 16, y: 150, width: 110, height: 46 });
    fireEvent.keyDown(window, { key: "c", altKey: true });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("underlines U and C only while Alt is held", () => {
    show();
    const dialog = screen.getByRole("dialog", { name: "Area for Heat" });
    expect(dialog.querySelectorAll("u")).toHaveLength(0);
    fireEvent.keyDown(window, { key: "Alt" });
    expect([...dialog.querySelectorAll("u")].map((letter) => letter.textContent)).toEqual(["U", "C"]);
    fireEvent.keyUp(window, { key: "Alt" });
    expect(dialog.querySelectorAll("u")).toHaveLength(0);
  });

  it("Alt+U inside a rectangle number field does not use the area", () => {
    const { onUse } = show();
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Rectangle X" }), { key: "u", altKey: true });
    expect(onUse).not.toHaveBeenCalled();
  });
});
