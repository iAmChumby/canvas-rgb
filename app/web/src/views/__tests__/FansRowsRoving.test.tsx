import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { patchSnap, refreshFans } from "@/lib/store";
import { FansView } from "@/views/FansView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The Fans table rows are one Tab stop (#723): Tab enters the rows once, ArrowUp and
// ArrowDown move between them, and looking around opens nothing. Each row's tick box
// stays in the Tab order, and Space on the row still ticks it.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let pageWidth = 1100;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get(this: HTMLElement) {
      return this.classList.contains("content") ? pageWidth : 0;
    },
  });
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

afterEach(async () => {
  vi.restoreAllMocks();
  cleanup();
  pageWidth = 1100;
  window.history.replaceState({}, "", "/fans/");
  patchSnap({ fans: null, fansError: null });
});

async function page() {
  await act(async () => {
    await refreshFans();
  });
  return render(
    <>
      <StripSlotsProvider>
        <header>
          <StripSlot kind="title" />
          <StripSlot kind="actions" />
        </header>
        <main className="content">
          <FansView />
        </main>
      </StripSlotsProvider>
    </>,
  );
}

const rowsOf = (container: HTMLElement) =>
  [...container.querySelectorAll<HTMLTableRowElement>(".fan-table tbody tr")];

describe("the Fans rows are one Tab stop (#723)", () => {
  it("gives the stop to one row alone, and leaves every tick box in the Tab order", async () => {
    const { container } = await page();
    await waitFor(() => expect(rowsOf(container).length).toBeGreaterThan(1));
    const rows = rowsOf(container);
    expect(rows.filter((r) => r.tabIndex === 0)).toHaveLength(1);
    expect(rows.filter((r) => r.tabIndex === -1)).toHaveLength(rows.length - 1);
    // The per-row tick boxes stay reachable by Tab, as they were.
    for (const row of rows) {
      const box = row.querySelector<HTMLButtonElement>('button[role="checkbox"]');
      expect(box?.tabIndex).toBe(0);
    }
  });

  it("moves between rows with ArrowDown and ArrowUp, and opens nothing", async () => {
    const { container } = await page();
    await waitFor(() => expect(rowsOf(container).length).toBeGreaterThan(1));
    const rows = rowsOf(container);
    const selected = rows.findIndex((r) => r.getAttribute("aria-selected") === "true");
    const stop = rows.findIndex((r) => r.tabIndex === 0);
    act(() => rows[stop]!.focus());
    fireEvent.keyDown(rows[stop]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(rows[stop + 1]);
    expect(rows[stop + 1]!.tabIndex).toBe(0);
    // The editor still belongs to the row that was selected: looking wrote nothing.
    expect(rows.findIndex((r) => r.getAttribute("aria-selected") === "true")).toBe(selected);
    fireEvent.keyDown(rows[stop + 1]!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(rows[stop]);
  });

  it("still ticks a header with Space on its row", async () => {
    const { container } = await page();
    await waitFor(() => expect(rowsOf(container).length).toBeGreaterThan(1));
    const rows = rowsOf(container);
    const stop = rows.findIndex((r) => r.tabIndex === 0);
    const row = rows[stop]!;
    act(() => row.focus());
    const box = row.querySelector<HTMLButtonElement>('button[role="checkbox"]')!;
    fireEvent.keyDown(row, { key: " " });
    await waitFor(() => expect(box.getAttribute("aria-checked")).toBe("true"));
    // The demo backend holds the tick: untick so later cases start clean.
    fireEvent.keyDown(row, { key: " " });
    await waitFor(() => expect(box.getAttribute("aria-checked")).toBe("false"));
  });
});
