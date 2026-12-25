import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { ColorPicker } from "@/components/ColorPicker";
import { HueRing } from "@/components/HueRing";

// #931: a disabled ring out of the tab order, an interrupted drag still saved, a second
// pointer never stealing a colour drag, and a short hex refused out loud on Enter/blur.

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
  window.matchMedia ??= ((query: string) =>
    ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList);
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
  if (!("requestAnimationFrame" in window)) {
    const w = window as unknown as { requestAnimationFrame: typeof requestAnimationFrame; cancelAnimationFrame: typeof cancelAnimationFrame };
    w.requestAnimationFrame = (cb: FrameRequestCallback) => window.setTimeout(() => cb(0), 0) as unknown as number;
    w.cancelAnimationFrame = (id: number) => clearTimeout(id);
  }
});

afterEach(cleanup);

function measure(el: HTMLElement, width = 100, height = 100): void {
  el.getBoundingClientRect = () =>
    ({ left: 0, width, top: 0, right: width, bottom: height, height, x: 0, y: 0, toJSON() {} }) as DOMRect;
}

describe("HueRing (#931)", () => {
  it("a disabled ring is out of the tab order", () => {
    const { container } = render(<HueRing value={10} label="Hue" disabled onChange={vi.fn()} />);
    const el = container.querySelector(".hue-ring") as HTMLElement;
    expect(el.getAttribute("tabindex")).toBe("-1");
    const { container: live } = render(<HueRing value={10} label="Live" onChange={vi.fn()} />);
    expect((live.querySelector(".hue-ring") as HTMLElement).getAttribute("tabindex")).toBe("0");
  });

  it("an interrupted drag (pointercancel) still commits the colour it showed", () => {
    const onChange = vi.fn();
    const onCommit = vi.fn();
    const { container } = render(<HueRing value={0} label="Hue" onChange={onChange} onCommit={onCommit} />);
    const el = container.querySelector(".hue-ring") as HTMLElement;
    measure(el);
    fireEvent.pointerDown(el, { clientX: 100, clientY: 50, pointerId: 1 });
    fireEvent.pointerMove(el, { clientX: 50, clientY: 100, pointerId: 1 });
    expect(onChange).toHaveBeenLastCalledWith(180);
    fireEvent.pointerCancel(el, { clientX: 50, clientY: 100, pointerId: 1 });
    expect(onCommit).toHaveBeenCalledWith(180);
  });

  it("a second pointer cannot move or commit the ring mid-drag", () => {
    const onChange = vi.fn();
    const onCommit = vi.fn();
    const { container } = render(<HueRing value={0} label="Hue" onChange={onChange} onCommit={onCommit} />);
    const el = container.querySelector(".hue-ring") as HTMLElement;
    measure(el);
    fireEvent.pointerDown(el, { clientX: 100, clientY: 50, pointerId: 1 });
    onChange.mockClear();
    fireEvent.pointerDown(el, { clientX: 50, clientY: 0, pointerId: 2 });
    fireEvent.pointerMove(el, { clientX: 0, clientY: 50, pointerId: 2 });
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.pointerCancel(el, { clientX: 0, clientY: 50, pointerId: 2 });
    expect(onCommit).not.toHaveBeenCalled();
    // The owner still drives and commits.
    fireEvent.pointerMove(el, { clientX: 50, clientY: 100, pointerId: 1 });
    expect(onChange).toHaveBeenLastCalledWith(180);
    fireEvent.pointerUp(el, { clientX: 50, clientY: 100, pointerId: 1 });
    expect(onCommit).toHaveBeenCalledWith(180);
  });
});

describe("ColorPicker second pointer (#931)", () => {
  function setup() {
    const onChange = vi.fn();
    const { container } = render(<ColorPicker label="Colour" value="#ff0000" onChange={onChange} />);
    const sv = container.querySelector(".picker-sv") as HTMLElement;
    const hue = container.querySelector(".picker-hue") as HTMLElement;
    measure(sv);
    measure(hue, 360);
    return { onChange, sv, hue };
  }

  it("only the first pointer drives the saturation square", () => {
    const { sv } = setup();
    fireEvent.pointerDown(sv, { clientX: 10, clientY: 90, pointerId: 1 });
    expect(sv.getAttribute("aria-valuetext")).toContain("saturation 10%");
    fireEvent.pointerDown(sv, { clientX: 90, clientY: 10, pointerId: 2 });
    fireEvent.pointerMove(sv, { clientX: 90, clientY: 10, pointerId: 2 });
    expect(sv.getAttribute("aria-valuetext")).toContain("saturation 10%");
    fireEvent.pointerMove(sv, { clientX: 20, clientY: 80, pointerId: 1 });
    expect(sv.getAttribute("aria-valuetext")).toContain("saturation 20%");
    fireEvent.pointerUp(sv, { clientX: 20, clientY: 80, pointerId: 1 });
    // Pointer 2 never owned the surface, so it still cannot drive it after the owner lifts.
    fireEvent.pointerMove(sv, { clientX: 90, clientY: 10, pointerId: 2 });
    expect(sv.getAttribute("aria-valuetext")).toContain("saturation 20%");
    // A fresh press can.
    fireEvent.pointerDown(sv, { clientX: 30, clientY: 70, pointerId: 3 });
    expect(sv.getAttribute("aria-valuetext")).toContain("saturation 30%");
    fireEvent.pointerUp(sv, { clientX: 30, clientY: 70, pointerId: 3 });
  });

  it("only the first pointer drives the hue strip, and cancel frees the surface", () => {
    const { hue } = setup();
    fireEvent.pointerDown(hue, { clientX: 0, pointerId: 1 });
    expect(hue.getAttribute("aria-valuenow")).toBe("0");
    fireEvent.pointerDown(hue, { clientX: 180, pointerId: 2 });
    fireEvent.pointerMove(hue, { clientX: 270, pointerId: 2 });
    expect(hue.getAttribute("aria-valuenow")).toBe("0");
    fireEvent.pointerCancel(hue, { clientX: 0, pointerId: 1 });
    fireEvent.pointerDown(hue, { clientX: 180, pointerId: 3 });
    expect(hue.getAttribute("aria-valuenow")).toBe("180");
    fireEvent.pointerUp(hue, { clientX: 180, pointerId: 3 });
  });
});

describe("ColorPicker short hex (#931)", () => {
  function setup() {
    const onChange = vi.fn();
    render(<ColorPicker label="Colour" value="#ff0000" onChange={onChange} />);
    const field = screen.getByLabelText("Colour hex value") as HTMLInputElement;
    return { onChange, field };
  }

  it("a short code is refused out loud on Enter, not silently thrown away", () => {
    const { onChange, field } = setup();
    fireEvent.change(field, { target: { value: "#FF" } });
    // Still being typed: not called wrong yet.
    expect(field.getAttribute("aria-invalid")).toBe("false");
    fireEvent.keyDown(field, { key: "Enter" });
    expect(onChange).not.toHaveBeenCalled();
    expect(field.value).toBe("#FF");
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(screen.getByText(/Enter 3 or 6 hex digits/)).toBeTruthy();
  });

  it("a refused code goes away when a swatch sets the color (#992 review)", () => {
    const onChange = vi.fn();
    const { container } = render(
      <ColorPicker label="Colour" value="#ff0000" swatches={[{ hex: "#00ff00", label: "Ink" }]} onChange={onChange} />,
    );
    const field = screen.getByLabelText("Colour hex value") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "#FF" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(field.getAttribute("aria-invalid")).toBe("true");

    fireEvent.click(container.querySelector(".picker-swatch") as HTMLElement);

    expect(field.value).toBe("#00ff00");
    expect(field.getAttribute("aria-invalid")).toBe("false");
    expect(screen.queryByText(/Enter 3 or 6 hex digits/)).toBeNull();
  });

  it("a refused code goes away when the square is dragged (#992 review)", () => {
    const onChange = vi.fn();
    const { container } = render(<ColorPicker label="Colour" value="#ff0000" onChange={onChange} />);
    const field = screen.getByLabelText("Colour hex value") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "#FF" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(field.getAttribute("aria-invalid")).toBe("true");

    const sv = container.querySelector(".picker-sv") as HTMLElement;
    measure(sv);
    fireEvent.pointerDown(sv, { clientX: 10, clientY: 90, pointerId: 1 });

    expect(field.value).not.toBe("#FF");
    expect(field.getAttribute("aria-invalid")).toBe("false");
  });

  it("a refused code goes away when a new value arrives from outside (#992 review)", () => {
    const onChange = vi.fn();
    const view = render(<ColorPicker label="Colour" value="#ff0000" onChange={onChange} />);
    const field = screen.getByLabelText("Colour hex value") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "#FF" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(field.getAttribute("aria-invalid")).toBe("true");

    view.rerender(<ColorPicker label="Colour" value="#0000ff" onChange={onChange} />);

    expect(field.value).toBe("#0000ff");
    expect(field.getAttribute("aria-invalid")).toBe("false");
  });

  it("a short code is refused out loud on blur, and typing again clears the mark", () => {
    const { onChange, field } = setup();
    fireEvent.change(field, { target: { value: "F" } });
    fireEvent.blur(field);
    expect(onChange).not.toHaveBeenCalled();
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(screen.getByText(/Enter 3 or 6 hex digits/)).toBeTruthy();
    fireEvent.change(field, { target: { value: "#00ff00" } });
    expect(field.getAttribute("aria-invalid")).toBe("false");
    fireEvent.keyDown(field, { key: "Enter" });
    expect(onChange).toHaveBeenCalledWith("#00ff00", "discrete");
  });
});
