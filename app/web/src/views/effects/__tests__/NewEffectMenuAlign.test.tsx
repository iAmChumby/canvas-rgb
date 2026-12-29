import { act, cleanup, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NewEffectMenu } from "@/views/effects/NewEffectMenu";

// The "New effect" menu opens at the key's left edge, not shifted left over the filters.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  window.matchMedia = ((query: string) =>
    ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList);
});

afterEach(cleanup);

function rect(left: number, top: number, width: number, height: number): DOMRect {
  return {
    left,
    right: left + width,
    top,
    bottom: top + height,
    width,
    height,
    x: left,
    y: top,
    toJSON: () => ({}),
  } as DOMRect;
}

describe("the New effect menu", () => {
  it("starts at the key's left edge when there is room", () => {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 1440 });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 900 });
    const anchor = createRef<HTMLSpanElement>();
    render(
      <>
        <span ref={anchor}>anchor</span>
        <NewEffectMenu anchor={anchor} open onClose={() => {}} onStack={() => {}} onPattern={() => {}} onCode={() => {}} />
      </>,
    );
    const key = anchor.current as HTMLElement;
    const panel = screen.getByRole("dialog", { name: "New effect" }) as HTMLElement;
    key.getBoundingClientRect = () => rect(604, 13, 136, 28);
    Object.defineProperty(panel, "offsetWidth", { configurable: true, value: 370 });
    Object.defineProperty(panel, "scrollHeight", { configurable: true, value: 240 });
    // Re-run placement the way the popover's resize listener does.
    act(() => window.dispatchEvent(new Event("resize")));
    expect(panel.style.left).toBe("604px");
  });
});
