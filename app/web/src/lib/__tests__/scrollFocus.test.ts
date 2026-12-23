// A pane takes a Tab stop only while it has more than it shows (#886). jsdom does no layout, so
// the two heights are set by hand; the browser check is tools/overflow-check.mjs's TALL list.

import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { scrollFocus } from "@/lib/scrollFocus";

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});
afterEach(() => document.body.replaceChildren());

function pane(content: number) {
  const el = document.body.appendChild(document.createElement("div"));
  el.style.overflowY = "auto";
  let height = content;
  Object.defineProperty(el, "clientHeight", { get: () => 100 });
  Object.defineProperty(el, "scrollHeight", { get: () => height });
  return { el, grow: (to: number) => (height = to) };
}

describe("scrollFocus", () => {
  it("takes no Tab stop while everything fits", () => {
    const { el } = pane(100);
    scrollFocus(el);
    expect(el.hasAttribute("tabindex")).toBe(false);
  });

  it("takes one when what arrives does not fit", async () => {
    const { el, grow } = pane(100);
    scrollFocus(el);
    grow(300);
    el.appendChild(document.createElement("p"));
    await vi.waitFor(() => expect(el.tabIndex).toBe(0));
  });
});
