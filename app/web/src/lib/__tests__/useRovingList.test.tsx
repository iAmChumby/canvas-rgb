import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { useRovingList, type RovingAxis } from "@/lib/useRovingList";

// A list is one Tab stop (#723): Tab enters it, the arrows move focus inside it, and moving the
// focus writes nothing. These are the shared hook's own rules; the scene strip and the Effects
// gallery are its first two users.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(cleanup);

function List({
  count = 4,
  active = 0,
  axis = "horizontal",
}: {
  count?: number;
  active?: number;
  axis?: RovingAxis;
}) {
  const ref = useRef<HTMLDivElement | null>(null);
  const roving = useRovingList({ container: ref, count, active, axis });
  return (
    <div ref={ref} role="list" aria-label="Keys" onKeyDown={roving.onKeyDown}>
      {Array.from({ length: count }, (_, i) => (
        // No tabIndex prop: the hook puts the one Tab stop on the items itself, as it must for a
        // shared component like the scene's Chip that takes none.
        <button key={i} type="button" data-roving-item="">
          {`Key ${i + 1}`}
        </button>
      ))}
    </div>
  );
}

const key = (n: number) => screen.getByRole("button", { name: `Key ${n}` });

/** Places the six keys in two rows of three, as a gallery lays its tiles out. */
function threeColumns() {
  screen.getAllByRole("button").forEach((el, i) => {
    const left = (i % 3) * 120;
    const top = Math.floor(i / 3) * 90;
    el.getBoundingClientRect = () =>
      ({
        left,
        right: left + 100,
        top,
        bottom: top + 80,
        width: 100,
        height: 80,
        x: left,
        y: top,
        toJSON: () => ({}),
      }) as DOMRect;
  });
}

describe("one list, one Tab stop", () => {
  it("gives the stop to the chosen item alone", () => {
    render(<List active={1} />);
    expect(key(1).tabIndex).toBe(-1);
    expect(key(2).tabIndex).toBe(0);
    expect(key(3).tabIndex).toBe(-1);
    expect(key(4).tabIndex).toBe(-1);
  });

  it("moves the focus with the arrows and writes nothing", () => {
    render(<List />);
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "ArrowRight" });
    expect(document.activeElement).toBe(key(2));
    fireEvent.keyDown(key(2), { key: "ArrowRight" });
    expect(document.activeElement).toBe(key(3));
    fireEvent.keyDown(key(3), { key: "ArrowLeft" });
    expect(document.activeElement).toBe(key(2));
  });

  it("keeps the Tab stop where the keyboard left it", () => {
    render(<List />);
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "ArrowRight" });
    expect(key(1).tabIndex).toBe(-1);
    expect(key(2).tabIndex).toBe(0);
    // Shift+Tab from the next control lands on the key the keyboard was last on.
    act(() => key(4).focus());
    expect(key(4).tabIndex).toBe(0);
    expect(key(2).tabIndex).toBe(-1);
  });

  it("remembers the item holding a focused descendant, not only the item itself (#930 A-283)", () => {
    // Items that hold a button of their own (a gallery tile): a mouse click focuses the
    // button inside the tile, and Tab must come back to that tile.
    function Tiles() {
      const ref = useRef<HTMLDivElement | null>(null);
      const roving = useRovingList({ container: ref, count: 3, active: 0 });
      return (
        <div ref={ref} onKeyDown={roving.onKeyDown}>
          {[0, 1, 2].map((i) => (
            <div key={i} data-roving-item="">
              <button type="button">{`Tile ${i + 1} key`}</button>
            </div>
          ))}
        </div>
      );
    }
    render(<Tiles />);
    const tiles = screen.getAllByRole("button").map((b) => b.parentElement as HTMLElement);
    act(() => screen.getByRole("button", { name: "Tile 3 key" }).focus());
    expect(tiles.map((t) => t.tabIndex)).toEqual([-1, -1, 0]);
  });

  it("wraps at the ends of a strip", () => {
    render(<List />);
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "ArrowLeft" });
    expect(document.activeElement).toBe(key(4));
    fireEvent.keyDown(key(4), { key: "ArrowRight" });
    expect(document.activeElement).toBe(key(1));
  });

  it("leaves Ctrl+Arrow to the owner: it is the reorder key", () => {
    render(<List />);
    act(() => key(2).focus());
    fireEvent.keyDown(key(2), { key: "ArrowLeft", ctrlKey: true });
    expect(document.activeElement).toBe(key(2));
  });

  it("Home and End go to the two ends", () => {
    render(<List />);
    act(() => key(2).focus());
    fireEvent.keyDown(key(2), { key: "End" });
    expect(document.activeElement).toBe(key(4));
    fireEvent.keyDown(key(4), { key: "Home" });
    expect(document.activeElement).toBe(key(1));
  });

  it("finds its items by the list's own marker when they carry none of the default", () => {
    // The scene strip's items are Chips, marked by the `data-scene` they already carry.
    function SceneKeys() {
      const ref = useRef<HTMLDivElement | null>(null);
      const roving = useRovingList({ container: ref, count: 3, active: 2, item: "button[data-scene]" });
      return (
        <div ref={ref} onKeyDown={roving.onKeyDown}>
          {["a", "b", "c"].map((id) => (
            <button key={id} type="button" data-scene={id}>
              {id}
            </button>
          ))}
        </div>
      );
    }
    render(<SceneKeys />);
    expect(document.querySelector<HTMLElement>('[data-scene="a"]')?.tabIndex).toBe(-1);
    expect(document.querySelector<HTMLElement>('[data-scene="c"]')?.tabIndex).toBe(0);
  });
});

describe("a list that runs down the page", () => {
  it("uses Up and Down, and leaves Left and Right alone", () => {
    render(<List axis="vertical" />);
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "ArrowDown" });
    expect(document.activeElement).toBe(key(2));
    fireEvent.keyDown(key(2), { key: "ArrowUp" });
    expect(document.activeElement).toBe(key(1));
    fireEvent.keyDown(key(1), { key: "ArrowRight" });
    expect(document.activeElement).toBe(key(1));
  });
});

describe("a gallery", () => {
  it("moves across the row with Left and Right", () => {
    render(<List count={6} axis="grid" />);
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "ArrowRight" });
    expect(document.activeElement).toBe(key(2));
  });

  it("moves a row with Up and Down, measured from the tiles as they are drawn", () => {
    render(<List count={6} axis="grid" />);
    threeColumns();
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "ArrowDown" });
    expect(document.activeElement).toBe(key(4));
    fireEvent.keyDown(key(4), { key: "ArrowUp" });
    expect(document.activeElement).toBe(key(1));
    act(() => key(2).focus());
    fireEvent.keyDown(key(2), { key: "ArrowDown" });
    expect(document.activeElement).toBe(key(5));
  });

  it("stops at the last row instead of wrapping into it", () => {
    render(<List count={6} axis="grid" />);
    threeColumns();
    act(() => key(4).focus());
    fireEvent.keyDown(key(4), { key: "ArrowDown" });
    expect(document.activeElement).toBe(key(4));
  });
});

describe("a list that shrank under the keyboard", () => {
  // The owner's count can run ahead of the items as rendered (a search narrowed the list, a
  // stack filled). The stop is clamped to the rendered items when the indices are laid out,
  // so the list never loses its one Tab stop.
  function ShrinkingList({ rendered, count, active = 0 }: { rendered: number; count: number; active?: number }) {
    const ref = useRef<HTMLDivElement | null>(null);
    const roving = useRovingList({ container: ref, count, active });
    return (
      <div ref={ref} onKeyDown={roving.onKeyDown}>
        {Array.from({ length: rendered }, (_, i) => (
          <button key={i} type="button" data-roving-item="">
            {`Key ${i + 1}`}
          </button>
        ))}
      </div>
    );
  }

  it("keeps exactly one stop on a rendered item when the named count runs past the list", () => {
    render(<ShrinkingList rendered={2} count={6} active={5} />);
    expect(key(1).tabIndex).toBe(-1);
    expect(key(2).tabIndex).toBe(0);
  });

  it("keeps exactly one stop when the list shrinks past the item the keyboard was on", () => {
    const view = render(<ShrinkingList rendered={4} count={4} />);
    act(() => key(1).focus());
    fireEvent.keyDown(key(1), { key: "End" });
    expect(document.activeElement).toBe(key(4));
    expect(key(4).tabIndex).toBe(0);
    // The list shrinks to two items while the stop sits on the fourth.
    view.rerender(<ShrinkingList rendered={2} count={4} />);
    const stops = screen.getAllByRole("button").filter((el) => el.tabIndex === 0);
    expect(stops).toHaveLength(1);
    expect(stops[0]).toBe(key(2));
    expect(key(1).tabIndex).toBe(-1);
  });

  it("needs no stop when nothing renders", () => {
    render(<ShrinkingList rendered={0} count={4} />);
    expect(screen.queryAllByRole("button")).toHaveLength(0);
  });
});
