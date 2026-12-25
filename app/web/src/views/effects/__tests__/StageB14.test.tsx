import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Frame } from "@/lib/preview";
import type { Stack } from "@/proto/Stack";
import type { StackLayer } from "@/proto/StackLayer";
import { Stage } from "@/views/effects/Stage";
import { StackAreaPicker } from "@/views/effects/StackAreaPicker";

// The stage's motion and drag keys (B14): reduced motion holds the picture after one frame,
// the Pause key holds it on demand, and Escape abandons a drag. The preview feed is captured
// here so frames can be pushed by hand.

const feed = vi.hoisted(() => ({ listener: null as ((frame: Frame) => void) | null }));

vi.mock("@/lib/stackPreview", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/stackPreview")>();
  return {
    ...actual,
    onStackFrame: (listener: (frame: Frame) => void) => {
      feed.listener = listener;
      return () => {
        feed.listener = null;
      };
    },
    startStackPreview: () => {},
    stopStackPreview: () => {},
    setStackPreviewStack: () => {},
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let reducedMotion = false;
let paints = 0;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: reducedMotion && query.includes("prefers-reduced-motion"),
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

beforeEach(() => {
  paints = 0;
  reducedMotion = false;
  document.documentElement.removeAttribute("data-motion");
  const ctx = new Proxy(
    {},
    {
      get: (_t, name) => {
        if (name === "createImageData") {
          return (w: number, h: number) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) });
        }
        if (name === "putImageData") return () => void (paints += 1);
        return () => {};
      },
      set: () => true,
    },
  );
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as unknown as CanvasRenderingContext2D);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  feed.listener = null;
});

const LAYER: StackLayer = {
  id: "l1",
  name: "Heat",
  effect: "solid",
  props: {},
  area: { kind: "rect", x: 20, y: 20, width: 100, height: 50 },
  blend: "normal",
  opacity: 100,
  visible: true,
};

const stackOf = (layer: StackLayer = LAYER): Stack => ({ id: "stack:Probe", layers: [layer] });

const FRAME: Frame = { width: 2, height: 2, rgb: new Uint8Array([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]) };

const emit = (frame: Frame = FRAME) => act(() => feed.listener?.(frame));

function draw(props: Partial<Parameters<typeof Stage>[0]> = {}) {
  return render(
    <Stage
      stack={stackOf()}
      canvas={null}
      devices={null}
      picked={null}
      parts={false}
      onSelect={() => {}}
      {...props}
    />,
  );
}

describe("the stack stage's picture", () => {
  it("paints one frame and holds it under reduced motion, then one more per change", () => {
    reducedMotion = true;
    const view = draw();
    emit();
    emit();
    // The loop is still after the first frame (AK-53).
    expect(paints).toBe(1);
    // A change earns one repaint, and only one.
    view.rerender(
      <Stage
        stack={stackOf({ ...LAYER, opacity: 50 })}
        canvas={null}
        devices={null}
        picked={null}
        parts={false}
        onSelect={() => {}}
      />,
    );
    emit();
    emit();
    expect(paints).toBe(2);
  });

  it("with a repaint signal, a paused stage waits for the preview answer instead of painting the old frame (A-115)", () => {
    const stage = (stack: Stack, repaintTick: number) => (
      <Stage
        stack={stack}
        canvas={null}
        devices={null}
        picked={null}
        parts={false}
        onSelect={() => {}}
        paused={true}
        repaintTick={repaintTick}
      />
    );
    const view = render(stage(stackOf(), 0));
    emit();
    expect(paints).toBe(1);
    // The stack changed, but the preview PUT has not answered yet (400 ms debounce): the feed
    // keeps streaming the old picture at 15 fps. Those frames must not spend the one repaint.
    view.rerender(stage(stackOf({ ...LAYER, opacity: 50 }), 0));
    emit();
    emit();
    expect(paints).toBe(1);
    // The preview request answered: the next frame is the new picture, painted once.
    view.rerender(stage(stackOf({ ...LAYER, opacity: 50 }), 1));
    emit();
    emit();
    expect(paints).toBe(2);
  });

  it("with a repaint signal, a paused stage still repaints once when its canvas changes (A-115)", () => {
    const canvasOf = (id: string) => ({ id, name: id, mode: "flow_across" as const, lights: [], deviceIds: [] });
    const stage = (canvas: ReturnType<typeof canvasOf>) => (
      <Stage
        stack={stackOf()}
        canvas={canvas}
        devices={null}
        picked={null}
        parts={false}
        onSelect={() => {}}
        paused={true}
        repaintTick={0}
      />
    );
    const view = render(stage(canvasOf("g-one")));
    emit();
    expect(paints).toBe(1);
    // The group/lights change under the same stack and the same repaint signal: the feed now
    // draws for the new canvas, so the stopped picture earns its one repaint from that, even
    // though no preview answer has applied.
    view.rerender(stage(canvasOf("g-two")));
    emit();
    emit();
    expect(paints).toBe(2);
  });

  it("under reduced motion with a repaint signal, a canvas change earns one repaint (A-115)", () => {
    reducedMotion = true;
    const canvasOf = (id: string) => ({ id, name: id, mode: "flow_across" as const, lights: [], deviceIds: [] });
    const stage = (canvas: ReturnType<typeof canvasOf>) => (
      <Stage
        stack={stackOf()}
        canvas={canvas}
        devices={null}
        picked={null}
        parts={false}
        onSelect={() => {}}
        repaintTick={0}
      />
    );
    const view = render(stage(canvasOf("g-one")));
    emit();
    expect(paints).toBe(1);
    view.rerender(stage(canvasOf("g-two")));
    emit();
    emit();
    expect(paints).toBe(2);
  });

  it("holds the picture while the Pause key is on and paints again when it plays", () => {
    const view = draw({ paused: true });
    emit();
    emit();
    expect(paints).toBe(1);
    view.rerender(
      <Stage
        stack={stackOf()}
        canvas={null}
        devices={null}
        picked={null}
        parts={false}
        onSelect={() => {}}
        paused={false}
      />,
    );
    emit();
    expect(paints).toBe(2);
  });
});

describe("a drag on the stage", () => {
  it("is abandoned by Escape, with no further change sent", () => {
    const onAreaChange = vi.fn();
    const onAreaCancel = vi.fn();
    const onAreaChangeEnd = vi.fn();
    draw({
      picked: LAYER,
      onAreaChange,
      onAreaCancel,
      onAreaChangeEnd,
      onDragActive: () => {},
    });
    const stage = document.querySelector<HTMLElement>(".rd-canvas")!;
    vi.spyOn(stage, "getBoundingClientRect").mockReturnValue({
      x: 0, y: 0, left: 0, top: 0, right: 640, bottom: 400, width: 640, height: 400, toJSON: () => ({}),
    } as DOMRect);
    const frame = document.querySelector<HTMLElement>(".rd-area-frame")!;
    const mouse = { pointerId: 1, pointerType: "mouse", buttons: 1 };
    act(() => {
      fireEvent.pointerDown(frame, { ...mouse, button: 0, clientX: 140, clientY: 90 });
      fireEvent.pointerMove(frame, { ...mouse, clientX: 180, clientY: 110 });
    });
    expect(onAreaChange).toHaveBeenCalled();
    act(() => {
      fireEvent.keyDown(document, { key: "Escape" });
    });
    expect(onAreaCancel).toHaveBeenCalledTimes(1);
    const sent = onAreaChange.mock.calls.length;
    // The drag is over: the pointer moving on sends nothing more.
    act(() => {
      fireEvent.pointerMove(frame, { ...mouse, clientX: 220, clientY: 130 });
    });
    expect(onAreaChange).toHaveBeenCalledTimes(sent);
  });
});

describe("a drag in the area picker", () => {
  const rectLayer: StackLayer = {
    ...LAYER,
    area: { kind: "rect", x: 16, y: 150, width: 110, height: 46 },
  };

  it("is abandoned by Escape, which keeps the picker open with the rectangle it had", async () => {
    const onClose = vi.fn();
    render(
      <StackAreaPicker layer={rectLayer} canvas={null} devices={null} onUse={() => {}} onClose={onClose} />,
    );
    const dialog = await screen.findByRole("dialog", { name: "Area for Heat" });
    const size = () => dialog.querySelector(".size-text")?.textContent;
    expect(size()).toBe("110 × 46");
    const svg = dialog.querySelector<SVGSVGElement>("svg.rd-desk")!;
    // jsdom has no pointer capture; the picker asks for it on every press.
    Object.assign(svg, {
      setPointerCapture: () => {},
      releasePointerCapture: () => {},
      hasPointerCapture: () => false,
    });
    vi.spyOn(svg, "getBoundingClientRect").mockReturnValue({
      x: 0, y: 0, left: 0, top: 0, right: 640, bottom: 400, width: 640, height: 400, toJSON: () => ({}),
    } as DOMRect);
    // A press outside the rectangle starts drawing a new one (the desk is 2 px per unit here).
    act(() => {
      fireEvent.pointerDown(svg, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 500, clientY: 100 });
      fireEvent.pointerMove(svg, { pointerId: 1, pointerType: "mouse", buttons: 1, clientX: 560, clientY: 160 });
    });
    expect(size()).not.toBe("110 × 46");
    act(() => {
      fireEvent.keyDown(document, { key: "Escape" });
    });
    // Escape abandons the drawing, not the whole dialog, and the old rectangle is back (DM14).
    expect(screen.getByRole("dialog", { name: "Area for Heat" })).toBeTruthy();
    expect(size()).toBe("110 × 46");
    expect(onClose).not.toHaveBeenCalled();
    // With no drag, Escape is the dialog's own close again.
    act(() => {
      fireEvent.keyDown(document, { key: "Escape" });
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
