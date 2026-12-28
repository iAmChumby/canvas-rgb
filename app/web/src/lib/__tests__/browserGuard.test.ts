// The guard that keeps WebView2's browser behaviour out of the editor window (#641). It is
// installed only in the Tauri host; the browser demo keeps its browser.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { canTakeEditorKey, installBrowserGuard } from "@/lib/browserGuard";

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

  it("refuses a file on a page that takes none, and leaves other drags alone (#937 A-025)", () => {
    const drag = (type: string, target: Element, kinds: string[]) => {
      const event = new Event(type, { bubbles: true, cancelable: true });
      const dataTransfer = { types: kinds, dropEffect: "copy" };
      Object.defineProperty(event, "dataTransfer", { value: dataTransfer });
      target.dispatchEvent(event);
      return { refused: event.defaultPrevented, effect: dataTransfer.dropEffect };
    };
    const host = mount('<input value="x"><section>takes files</section>');
    const input = host.querySelector("input")!;
    const importer = host.querySelector("section")!;
    importer.addEventListener("dragover", (event) => event.preventDefault());

    for (const type of ["dragover", "drop"]) {
      expect(drag(type, document.body, ["Files"]), type).toEqual({ refused: true, effect: "none" });
      expect(drag(type, input, ["text/plain"]), type).toEqual({ refused: false, effect: "copy" });
    }
    // The page that imports files took the drag first: the pointer keeps saying "copy".
    expect(drag("dragover", importer, ["Files"])).toEqual({ refused: true, effect: "copy" });
  });

  it("the shared undo guard rejects AltGr and open surfaces", () => {
    const host = mount('<input><select><option>one</option></select><p>plain</p>');
    const input = host.querySelector("input")!;
    const select = host.querySelector("select")!;
    const plain = host.querySelector("p")!;
    const keyOn = (target: Element, init: KeyboardEventInit = {}) => {
      const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(event);
      return event;
    };

    expect(canTakeEditorKey(keyOn(plain, { key: "z", ctrlKey: true }))).toBe(true);
    expect(canTakeEditorKey(keyOn(plain, { key: "z", metaKey: true }))).toBe(true);
    expect(canTakeEditorKey(keyOn(plain, { key: "z", ctrlKey: true, altKey: true }))).toBe(false);
    expect(canTakeEditorKey(keyOn(plain, { key: "z", ctrlKey: true, shiftKey: true }))).toBe(true);
    expect(canTakeEditorKey(keyOn(input, { key: "z", ctrlKey: true }))).toBe(false);
    expect(canTakeEditorKey(keyOn(select, { key: "z", ctrlKey: true }))).toBe(false);
    expect(canTakeEditorKey(keyOn(plain, { key: "z", ctrlKey: true }), true)).toBe(false);
    const taken = keyOn(plain, { key: "z", ctrlKey: true });
    taken.preventDefault();
    expect(canTakeEditorKey(taken)).toBe(false);

    const popover = document.createElement("div");
    popover.className = "popover";
    popover.setAttribute("role", "dialog");
    const inside = document.createElement("button");
    popover.append(inside);
    host.append(popover);
    expect(canTakeEditorKey(keyOn(inside, { key: "z", ctrlKey: true }))).toBe(false);
    expect(canTakeEditorKey(keyOn(plain, { key: "z", ctrlKey: true }))).toBe(false);
    popover.setAttribute("inert", "");
    expect(canTakeEditorKey(keyOn(plain, { key: "z", ctrlKey: true }))).toBe(true);

    // An editor panel on the page's own undo stack carries role="dialog" for its focus trap;
    // a field, select or popover inside it still keeps its own keys.
    const panel = document.createElement("section");
    panel.setAttribute("role", "dialog");
    panel.setAttribute("data-page-undo", "true");
    const panelKey = document.createElement("button");
    const panelSelect = document.createElement("select");
    panel.append(panelKey, panelSelect);
    host.append(panel);
    expect(canTakeEditorKey(keyOn(panelKey, { key: "z", ctrlKey: true }))).toBe(true);
    expect(canTakeEditorKey(keyOn(panelSelect, { key: "z", ctrlKey: true }))).toBe(false);
    popover.removeAttribute("inert");
    expect(canTakeEditorKey(keyOn(panelKey, { key: "z", ctrlKey: true }))).toBe(false);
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
