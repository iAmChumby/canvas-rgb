"use client";

// One list, one Tab stop (#723).
//
// A list of keys or tiles is a composite control, not a row of controls: Tab enters it once and
// lands on the item it last held, the arrows move focus inside it, and Home and End go to its two
// ends. Moving focus writes nothing: the owner looks before they choose. The keys the app uses for
// something else (Ctrl+Arrow reorders a scene key) are left alone.
//
// The conventions are the ones `components/Segmented.tsx` already keeps: the item that is picked
// holds tabIndex 0 and every other item holds -1, so Shift+Tab walks past the list in one step too.
// The hook sets that on the items themselves, because a list's item is often a shared component
// (the scene's Chip) that takes no tabIndex prop of its own; React never writes it back. The items
// are found through `item` - `data-roving-item`, unless the list names its own marker.

import { useEffect, useLayoutEffect, useState, type KeyboardEvent, type RefObject } from "react";

/** Which arrows move focus: a strip's Left/Right, a column's Up/Down, or both for a grid. */
export type RovingAxis = "horizontal" | "vertical" | "grid";

export interface RovingListOptions {
  /** The box the items are in: it holds the key handler and it is where the items are found. */
  container: RefObject<HTMLElement | null>;
  /**
   * How many items the list has. The stop itself is clamped to the items as rendered when
   * the tab indices are laid out, so a count that runs ahead of the rendered list (a filter
   * narrowed it) can never strand the Tab stop past the last item.
   */
  count: number;
  /** The item that holds the Tab stop until the keyboard moves inside the list (the picked one). */
  active?: number;
  axis?: RovingAxis;
  /** What one item looks like inside the container. The default marker is `data-roving-item`. */
  item?: string;
}

export interface RovingList {
  /** ArrowLeft/Right, ArrowUp/Down and Home/End move focus inside the list; nothing is written. */
  onKeyDown: (event: KeyboardEvent<HTMLElement>) => void;
  /** Moves focus as an arrow press does. */
  focusItem: (index: number) => void;
  /** Remembers a new place for the Tab stop (a list whose items moved under the focus). */
  stopAt: (index: number) => void;
}

const DEFAULT_ITEM = "[data-roving-item]";

/** The items of one list, in the order they are drawn. */
function itemsOf(container: HTMLElement | null, item: string): HTMLElement[] {
  if (!container) return [];
  return [...container.querySelectorAll<HTMLElement>(item)];
}

/**
 * How many items stand in one row of a grid: a grid of equal tiles, as the Effects gallery is.
 * A window that lays the grid out differently (a wider pane, a narrower window) is measured as it
 * is now, so Up and Down keep to the row the person sees.
 */
function rowLength(items: HTMLElement[]): number {
  const first = items[0]?.getBoundingClientRect();
  if (!first) return 1;
  let inRow = 0;
  for (const item of items) {
    if (Math.abs(item.getBoundingClientRect().top - first.top) > 1) break;
    inRow += 1;
  }
  return Math.max(1, inRow);
}

export function useRovingList({
  container,
  count,
  active = 0,
  axis = "horizontal",
  item = DEFAULT_ITEM,
}: RovingListOptions): RovingList {
  /** The item the keyboard left the focus on, or null while it has never been inside the list. */
  const [moved, setMoved] = useState<number | null>(null);
  const last = Math.max(0, count - 1);
  const stop = moved === null ? Math.min(Math.max(active, 0), last) : Math.min(moved, last);

  const stopAt = (index: number) => setMoved(index);

  // One Tab stop: the item the keyboard is on holds 0, every other item holds -1. The stop is
  // clamped to the items as they are rendered, not to the count the owner named: a list that
  // shrank under the keyboard (a search narrowed it, a stack filled) must still hold its one
  // stop, or Tab would skip the list entirely. No items rendered, no stop needed.
  useLayoutEffect(() => {
    const items = itemsOf(container.current, item);
    const at = Math.min(stop, items.length - 1);
    items.forEach((el, i) => {
      el.tabIndex = i === at ? 0 : -1;
    });
  });

  // Tab entered the list, or a press landed in it: the stop stays where the keyboard left it.
  useEffect(() => {
    const box = container.current;
    if (!box) return;
    const onFocus = (event: FocusEvent) => {
      // The focused element may be a descendant of the item (a tile's own button), as it may
      // be in onKeyDown below: remember the item that contains it.
      const target = event.target as HTMLElement;
      const at = itemsOf(box, item).findIndex((el) => el === target || el.contains(target));
      if (at >= 0) setMoved(at);
    };
    box.addEventListener("focusin", onFocus);
    return () => box.removeEventListener("focusin", onFocus);
  }, [container, item]);

  const focusItem = (index: number) => {
    const items = itemsOf(container.current, item);
    if (index < 0 || index >= items.length) return;
    setMoved(index);
    items[index]?.focus();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.defaultPrevented) return;
    // The app's own keys come first: Ctrl+Arrow moves a scene key, and Alt or Meta belong to
    // the window. Shift is left alone too, so a text selection inside a tile still works.
    if (event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    const items = itemsOf(container.current, item);
    if (items.length === 0) return;
    const target = event.target as HTMLElement;
    const at = items.findIndex((el) => el === target || el.contains(target));
    // The key came from a control that is not one of the list's items (the strip's "+" key).
    if (at < 0) return;
    const step = (delta: number, wrap: boolean): number | null => {
      const next = at + delta;
      if (next >= 0 && next < items.length) return next;
      if (wrap) return (next + items.length) % items.length;
      return null;
    };
    let next: number | null = null;
    switch (event.key) {
      case "ArrowLeft":
        if (axis !== "vertical") next = step(-1, axis === "horizontal");
        break;
      case "ArrowRight":
        if (axis !== "vertical") next = step(1, axis === "horizontal");
        break;
      case "ArrowUp":
        if (axis !== "horizontal") next = step(-(axis === "grid" ? rowLength(items) : 1), false);
        break;
      case "ArrowDown":
        if (axis !== "horizontal") next = step(axis === "grid" ? rowLength(items) : 1, false);
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = items.length - 1;
        break;
      default:
        return;
    }
    // The arrow is the list's, not the page's: it must not scroll the strip or the window, even
    // at an end where the focus stays.
    event.preventDefault();
    if (next !== null && next !== at) focusItem(next);
  };

  return { onKeyDown, focusItem, stopAt };
}
