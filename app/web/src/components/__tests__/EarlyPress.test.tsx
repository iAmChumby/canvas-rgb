// A surface answers a press from the first frame it is on screen. The press is made from a parent's
// layout effect: after the surface is in the page, before any passive effect has run, which is
// where a very quick person lands when an answer or a timer drew the surface.

import { cleanup, render } from "@testing-library/react";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Popover } from "@/components/Popover";
import { CommandPalette } from "@/components/CommandPalette";

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});
afterEach(cleanup);

function AtOnce({ press, children }: { press: () => void; children: ReactNode }) {
  useLayoutEffect(() => press(), [press]);
  return <>{children}</>;
}

const pressOutside = () => void document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
const escape = () => void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
const enter = () => void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));

function Menu({ press, onClose }: { press: () => void; onClose: () => void }) {
  const anchor = useRef<HTMLButtonElement>(null);
  return (
    <AtOnce press={press}>
      <button ref={anchor}>Open</button>
      <Popover open onClose={onClose} anchor={anchor} label="Menu">
        <button>One</button>
      </Popover>
    </AtOnce>
  );
}

describe("a press in a surface's first frame", () => {
  it.each([
    ["outside press", pressOutside],
    ["Escape", escape],
  ])("closes a popover: %s", (_name, press) => {
    const onClose = vi.fn();
    render(<Menu press={press} onClose={onClose} />);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("runs the command palette's picked command on Enter", () => {
    const run = vi.fn();
    render(
      <AtOnce press={enter}>
        <CommandPalette commands={[{ id: "a", group: "Pages", label: "Go", run }]} onClose={() => undefined} />
      </AtOnce>,
    );
    expect(run).toHaveBeenCalledTimes(1);
  });
});
