import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SceneStrip } from "@/views/scenes/SceneStrip";
import type { Scene } from "@/proto/Scene";

// The scene strip's grip (#742, UN73): every key draws its grip at rest, a press that starts on
// the grip is the drag start, the insertion marker stands in the gap the key would land in while
// the drag lasts, and it is gone after the drop.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// jsdom has no PointerEvent and no pointer capture; a MouseEvent carries clientX just as well.
if (!("PointerEvent" in window)) {
  class PE extends MouseEvent {
    pointerId: number;
    pointerType: string;
    constructor(type: string, init: PointerEventInit = {}) {
      super(type, init);
      this.pointerId = init.pointerId ?? 1;
      this.pointerType = init.pointerType ?? "mouse";
    }
  }
  (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
}

afterEach(() => {
  cleanup();
});

const rect = (left: number, width: number) =>
  ({
    left,
    right: left + width,
    width,
    top: 0,
    bottom: 40,
    height: 40,
    x: left,
    y: 0,
    toJSON: () => ({}),
  }) as DOMRect;

function scene(id: string, name: string): Scene {
  return { id, name, rev: 1, groups: [] };
}

const SCENES = [scene("a", "Night"), scene("b", "Evening"), scene("c", "Morning")];

/** The keys are 100 px wide and 8 px apart, as the strip lays them out. */
function place(el: HTMLElement, left: number, width = 100) {
  el.getBoundingClientRect = () => rect(left, width);
}

/** The strip and its keys, with their places measured. */
function measure(root: HTMLElement) {
  const keys = [...root.querySelectorAll<HTMLButtonElement>("button[data-scene]")];
  const strip = keys[0]?.parentElement as HTMLElement;
  place(strip, 0, 400);
  const pin = strip.querySelector<HTMLElement>("[data-pin]");
  if (pin) place(pin, 352, 48);
  keys.forEach((key, i) => place(key, 4 + i * 108));
  strip.scrollLeft = 0;
  return { strip, keys };
}

describe("the scene strip's grip (#742)", () => {
  it("each key shows its grip at rest, the grip starts the drag, and the marker is gone after the drop", () => {
    const onReorder = vi.fn();
    const view = render(
      <SceneStrip scenes={SCENES} active="a" onSet={vi.fn()} onNew={vi.fn()} onReorder={onReorder} />,
    );
    const { keys } = measure(view.container);

    // Every key draws its grip at rest, inside the key that a press on it lifts.
    const grips = keys.map((key) => key.querySelector("[data-scene-grip]"));
    expect(grips).toHaveLength(3);
    for (const grip of grips) expect(grip).not.toBeNull();
    expect(screen.queryByTestId("strip-marker")).toBeNull();

    // The press starts on the first key's grip itself: past the threshold the key is lifted.
    fireEvent.pointerDown(grips[0]!, { pointerType: "mouse", clientX: 10, clientY: 20, button: 0 });
    fireEvent.pointerMove(window, { pointerType: "mouse", clientX: 200, clientY: 20, buttons: 1 });

    // While the drag lasts the insertion marker stands in the gap between the second and third keys.
    const marker = screen.getByTestId("strip-marker");
    const second = keys[1]!.getBoundingClientRect();
    const third = keys[2]!.getBoundingClientRect();
    const left = parseFloat(marker.style.left);
    expect(left).toBeGreaterThan(second.right);
    expect(left).toBeLessThan(third.left);

    // The drop writes the new order once, and the marker is gone.
    fireEvent.pointerUp(window, { pointerType: "mouse", clientX: 200, clientY: 20 });
    expect(onReorder).toHaveBeenCalledTimes(1);
    expect(onReorder).toHaveBeenCalledWith(["b", "a", "c"]);
    expect(screen.queryByTestId("strip-marker")).toBeNull();
  });
});
