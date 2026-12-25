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
  const view = render(<StackAreaPicker layer={LAYER} canvas={null} devices={null} onUse={onUse} onClose={onClose} />);
  return { onUse, onClose, view };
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

// Restored for the desktop from the phone tests deleted with the phone layout (#934): the picker
// is the same dialog at every size, and its focus contract is the builder's, not the sheet's.
describe("the area picker's focus", () => {
  const FOCUSABLE =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

  it("keeps focus where the person put it across a rebuild (the builder's status poll)", () => {
    const { onUse, onClose, view } = show();
    const device = screen.getByRole("radio", { name: "Device" });
    device.focus();
    // The builder re-renders on each poll with fresh prop objects; the picker must not take the
    // focus back to the dialog.
    for (let i = 0; i < 2; i += 1) {
      view.rerender(<StackAreaPicker layer={{ ...LAYER }} canvas={null} devices={null} onUse={onUse} onClose={onClose} />);
    }
    expect(document.activeElement).toBe(device);
  });

  it("traps Tab inside the picker, at its last control and its first", () => {
    show();
    const dialog = screen.getByRole("dialog", { name: "Area for Heat" });
    const items = Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE));
    const first = items[0]!;
    const last = items[items.length - 1]!;
    last.focus();
    fireEvent.keyDown(document.body, { key: "Tab" });
    expect(document.activeElement).toBe(first);
    first.focus();
    fireEvent.keyDown(document.body, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(last);
  });
});
