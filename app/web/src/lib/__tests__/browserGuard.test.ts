// The guard that keeps WebView2's browser behaviour out of the editor window (#641). It is
// installed only in the Tauri host; the browser demo keeps its browser.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { installBrowserGuard } from "@/lib/browserGuard";

type TestWindow = Window & { __TAURI__?: unknown };

let cleanup: (() => void) | null = null;

function withHost(): void {
  (window as TestWindow).__TAURI__ = {
    core: { invoke: async () => null },
    event: { listen: async () => () => undefined },
  };
}

function withoutHost(): void {
  delete (window as TestWindow).__TAURI__;
}

function mount(html: string): HTMLElement {
  const host = document.createElement("div");
  host.innerHTML = html;
  document.body.append(host);
  return host;
}

function contextMenu(target: Element): MouseEvent {
  const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

function dragStart(target: Element): Event {
  const event = new Event("dragstart", { bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

function key(init: KeyboardEventInit): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  document.body.dispatchEvent(event);
  return event;
}

function wheel(init: WheelEventInit): WheelEvent {
  const event = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init });
  document.body.dispatchEvent(event);
  return event;
}

beforeEach(() => {
  withHost();
  cleanup = installBrowserGuard();
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  withoutHost();
  document.body.replaceChildren();
});

describe("the browser guard in the Tauri host", () => {
  it("refuses the context menu on a link and leaves a text field's native menu alone", () => {
    const host = mount('<a href="https://example.com/">an outside link</a><input value="x"><p>words</p>');
    const link = host.querySelector("a[href]")!;
    const input = host.querySelector("input")!;
    const words = host.querySelector("p")!;

    expect(contextMenu(link).defaultPrevented).toBe(true);
    expect(contextMenu(words).defaultPrevented).toBe(true);
    expect(contextMenu(input).defaultPrevented).toBe(false);

    const editable = document.createElement("div");
    editable.setAttribute("contenteditable", "true");
    host.append(editable);
    expect(contextMenu(editable).defaultPrevented).toBe(false);
  });

  it("refuses a dragstart on a link and an image, and only those", () => {
    const host = mount('<a href="https://example.com/">link</a><img alt=""><div>plain</div>');
    const link = host.querySelector("a[href]")!;
    const image = host.querySelector("img")!;
    const plain = host.querySelector("div")!;

    expect(dragStart(link).defaultPrevented).toBe(true);
    expect(dragStart(image).defaultPrevented).toBe(true);
    expect(dragStart(plain).defaultPrevented).toBe(false);
  });

  it("refuses every browser key and leaves the editor's own keys working", () => {
    for (const init of [
      { key: "F5" },
      { key: "r", ctrlKey: true },
      { key: "r", ctrlKey: true, shiftKey: true },
      { key: "p", ctrlKey: true },
      { key: "f", ctrlKey: true },
      { key: "g", ctrlKey: true },
      { key: "u", ctrlKey: true },
      { key: "s", ctrlKey: true },
      { key: "=", ctrlKey: true },
      { key: "+", ctrlKey: true },
      { key: "-", ctrlKey: true },
      { key: "0", ctrlKey: true },
      { key: "ArrowLeft", altKey: true },
      { key: "ArrowRight", altKey: true },
    ]) {
      expect(key(init).defaultPrevented, JSON.stringify(init)).toBe(true);
    }

    // The app's own keys are not the browser's: palette, undo, redo, duplicate, select all,
    // clipboard and a bare Escape.
    const took: string[] = [];
    const listener = (event: KeyboardEvent) => took.push(event.key);
    window.addEventListener("keydown", listener);
    try {
      for (const init of [
        { key: "k", ctrlKey: true },
        { key: "z", ctrlKey: true },
        { key: "z", ctrlKey: true, shiftKey: true },
        { key: "y", ctrlKey: true },
        { key: "d", ctrlKey: true },
        { key: "a", ctrlKey: true },
        { key: "c", ctrlKey: true },
        { key: "v", ctrlKey: true },
        { key: "x", ctrlKey: true },
        { key: "Escape" },
      ]) {
        const event = key(init);
        expect(event.defaultPrevented, JSON.stringify(init)).toBe(false);
        expect(took).toContain(init.key);
      }
    } finally {
      window.removeEventListener("keydown", listener);
    }
  });

  it("refuses Ctrl+wheel zoom and lets a plain wheel scroll", () => {
    expect(wheel({ ctrlKey: true, deltaY: 120 }).defaultPrevented).toBe(true);
    expect(wheel({ deltaY: 120 }).defaultPrevented).toBe(false);
  });

  it("refuses a file dropped anywhere in the window (#937 A-025)", () => {
    // A drop outside the Effects import area must not navigate the window to the file.
    for (const type of ["dragover", "drop"]) {
      const event = new Event(type, { bubbles: true, cancelable: true });
      document.body.dispatchEvent(event);
      expect(event.defaultPrevented, type).toBe(true);
    }
  });

  it("installs nothing when the editor runs in a plain browser", () => {
    cleanup?.();
    cleanup = null;
    withoutHost();

    const noop = installBrowserGuard();
    const link = mount('<a href="https://example.com/">link</a>').firstElementChild as HTMLElement;

    expect(contextMenu(link).defaultPrevented).toBe(false);
    expect(dragStart(link).defaultPrevented).toBe(false);
    expect(key({ key: "F5" }).defaultPrevented).toBe(false);
    expect(wheel({ ctrlKey: true }).defaultPrevented).toBe(false);
    noop();
  });
});
