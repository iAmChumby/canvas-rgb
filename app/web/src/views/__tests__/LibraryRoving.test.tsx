import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Library } from "@/views/effects/Library";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { StackLayer } from "@/proto/StackLayer";

// The builder library is one Tab stop (#723): Tab enters the tiles once, the arrows cross
// the grid, and crossing the tiles adds nothing. Space and Enter keep their lift job.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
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
});

afterEach(cleanup);

const effect = (id: string, name: string): EffectSummary =>
  ({
    id,
    name,
    description: `${name} description`,
    needs: { inputs: [] },
    favorite: false,
    kind: "canvas",
  }) as unknown as EffectSummary;

const layer = (id: string): StackLayer =>
  ({
    id,
    name: id,
    effect: "rain",
    props: {},
    area: { kind: "canvas" },
    blend: "screen",
    opacity: 80,
    visible: true,
  }) as unknown as StackLayer;

/** Puts the tiles in two columns, as the library grid draws them. */
function twoColumns(tiles: HTMLElement[]) {
  tiles.forEach((el, i) => {
    const left = (i % 2) * 110;
    const top = Math.floor(i / 2) * 90;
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

const EFFECTS = () => [effect("rain", "Rain"), effect("snow", "Snow"), effect("waves", "Waves"), effect("heat", "Heat")];

function library(over: { layers?: StackLayer[] } = {}) {
  const onAdd = vi.fn();
  const onLiftKey = vi.fn();
  const onWriteCode = vi.fn();
  const tree = (layers: StackLayer[]) => (
    <Library
      mode="rail"
      effects={EFFECTS()}
      layers={layers}
      problem={null}
      onAdd={onAdd}
      onLiftStart={vi.fn()}
      onLiftKey={onLiftKey}
      onWriteCode={onWriteCode}
    />
  );
  const view = render(tree(over.layers ?? []));
  const tiles = () => [...view.container.querySelectorAll<HTMLButtonElement>(".rd-library-tile")];
  twoColumns(tiles());
  return { ...view, tiles: tiles(), tilesNow: tiles, tree, onAdd, onLiftKey, onWriteCode };
}

describe("the library tiles are one Tab stop (#723)", () => {
  it("gives the stop to one tile alone, the code tile included in the crossing", () => {
    const { tiles } = library();
    // Four effects and the "New HTML effect" tile.
    expect(tiles).toHaveLength(5);
    expect(tiles.filter((t) => t.tabIndex === 0)).toHaveLength(1);
    expect(tiles.filter((t) => t.tabIndex === -1)).toHaveLength(4);
  });

  it("moves across the row and down a row with the arrows, and adds nothing", () => {
    const { tiles, onAdd } = library();
    act(() => tiles[0]!.focus());
    fireEvent.keyDown(tiles[0]!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(tiles[1]);
    fireEvent.keyDown(tiles[1]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(tiles[3]);
    fireEvent.keyDown(tiles[3]!, { key: "ArrowLeft" });
    expect(document.activeElement).toBe(tiles[2]);
    // Looking around never adds a layer.
    expect(onAdd).not.toHaveBeenCalled();
  });

  it("keeps the Tab stop where the keyboard left it, and End reaches the code tile", () => {
    const { tiles } = library();
    act(() => tiles[0]!.focus());
    fireEvent.keyDown(tiles[0]!, { key: "End" });
    expect(document.activeElement).toBe(tiles[4]);
    expect(tiles[4]!.textContent).toContain("New HTML effect");
    expect(tiles[4]!.tabIndex).toBe(0);
    expect(tiles[0]!.tabIndex).toBe(-1);
  });

  it("leaves Space and Enter to the lift on the tile", () => {
    const { tiles, onLiftKey } = library();
    act(() => tiles[0]!.focus());
    fireEvent.keyDown(tiles[0]!, { key: " " });
    expect(onLiftKey).toHaveBeenCalled();
    expect(document.activeElement).toBe(tiles[0]);
  });

  it("holds no stop on a tile that refuses, and the code tile is the stop then", () => {
    const { tiles } = library({ layers: ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"].map(layer) });
    const effectTiles = tiles.slice(0, 4);
    for (const t of effectTiles) expect(t.disabled).toBe(true);
    const stops = tiles.filter((t) => t.tabIndex === 0);
    expect(stops).toHaveLength(1);
    expect(stops[0]).toBe(tiles[4]);
    act(() => tiles[4]!.focus());
    fireEvent.keyDown(tiles[4]!, { key: "ArrowLeft" });
    // No enabled tile stands to the left: the focus stays where it is.
    expect(document.activeElement).toBe(tiles[4]);
  });

  it("search still names the scope (#746)", () => {
    library();
    expect(screen.getByRole("searchbox").getAttribute("placeholder")).toBe("Search effects");
  });

  it("keeps its one stop when the search narrows the grid under the keyboard", () => {
    const { tiles, tilesNow } = library();
    act(() => tiles[0]!.focus());
    fireEvent.keyDown(tiles[0]!, { key: "End" });
    expect(document.activeElement).toBe(tiles[4]);
    // Narrow the grid to one matching effect (plus the code tile) while the stop is on the
    // last tile: exactly one rendered tile must hold Tab's stop, and Tab must reach it.
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "Rain" } });
    const now = tilesNow();
    expect(now).toHaveLength(2);
    const stops = now.filter((t) => t.tabIndex === 0);
    expect(stops).toHaveLength(1);
    act(() => stops[0]!.focus());
    fireEvent.keyDown(stops[0]!, { key: "ArrowLeft" });
    expect(document.activeElement).toBe(now.find((t) => t !== stops[0]));
  });

  it("keeps its one stop on the code tile when the stack fills under the keyboard", () => {
    const { tiles, tilesNow, tree, rerender } = library();
    act(() => tiles[0]!.focus());
    fireEvent.keyDown(tiles[0]!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(tiles[1]);
    // The stack fills: every effect tile refuses now, and only the code tile can hold the stop.
    rerender(tree(["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"].map(layer)));
    const now = tilesNow();
    const stops = now.filter((t) => t.tabIndex === 0);
    expect(stops).toHaveLength(1);
    expect(stops[0]!.textContent).toContain("New HTML effect");
    for (const t of now.slice(0, 4)) expect(t.tabIndex).toBe(-1);
  });

  it("keeps built-in mask tiles enabled and reachable at eight layers", () => {
    const { tilesNow } = library({ layers: ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"].map(layer) });
    fireEvent.click(screen.getByRole("radio", { name: "Masks" }));
    const now = tilesNow();
    const maskTiles = now.slice(0, 4);
    for (const t of maskTiles) expect(t.disabled).toBe(false);
    expect(now.filter((t) => t.tabIndex === 0)).toHaveLength(1);
  });
});
