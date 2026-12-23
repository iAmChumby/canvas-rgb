// Ctrl+Z on the stack builder at phone width. The closed layer sheet stays in the DOM, and it
// claimed `aria-modal`, so the builder took it for an open surface and dropped its own keys.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { refreshAll } from "@/lib/store";
import { cleanupHistory } from "@/test/historyGuard";
import { EffectsView } from "@/views/EffectsView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: query === "(max-width: 720px)",
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(() => {
  cleanup();
  cleanupHistory();
});

describe("the stack builder on a phone", () => {
  it("takes back a hidden layer with Ctrl+Z", async () => {
    window.history.replaceState({}, "", "/effects/?stack=Sunset%20glow&state=complete,stack");
    await refreshAll();
    render(<EffectsView />);
    const hide = await screen.findByRole("button", { name: "Hide Sparkles" });
    act(() => void fireEvent.click(hide));
    const show = screen.getByRole("button", { name: "Show Sparkles" });
    act(() => void fireEvent.keyDown(show, { key: "z", ctrlKey: true }));
    expect(screen.getByRole("button", { name: "Hide Sparkles" })).toBeTruthy();
  });
});
