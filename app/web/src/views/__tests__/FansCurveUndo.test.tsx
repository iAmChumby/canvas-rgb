import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { patchSnap, refreshFans } from "@/lib/store";
import type { FanMode } from "@/proto/FanMode";
import type { FansStatus } from "@/proto/FansStatus";
import { FansView } from "@/views/FansView";
import { StripSlotsProvider } from "@/shell/PageHeader";

// #473 row 6: the fan curve's undo takes keyboard shortcuts (Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y),
// a Redo, and 100 steps — and a key in a text field, or with AltGr, is never the curve's.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/fans/",
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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
      return this.classList.contains("content") ? 1100 : 0;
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
  Element.prototype.setPointerCapture = () => {};
  Element.prototype.releasePointerCapture = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
  window.history.replaceState({}, "", "/fans/");
  patchSnap({ fans: null, fansError: null });
});

const CURVE: FanMode = {
  mode: "curve",
  source: { type: "cpu" },
  points: [
    { temp_c: 30, percent: 30 },
    { temp_c: 50, percent: 45 },
    { temp_c: 70, percent: 70 },
    { temp_c: 85, percent: 100 },
  ],
};

let service: { modes: Record<string, FanMode>; profile: string };
let base: FansStatus;
const sent: FanMode[] = [];

function answer(): FansStatus {
  return {
    ...base,
    active_profile: service.profile,
    headers: base.headers.map((h) => {
      const mode = service.modes[h.id] ?? { mode: "bios" as const };
      return { ...h, mode, on_bios: mode.mode === "bios" };
    }),
  };
}

/** The fans page on the CPU fan in curve mode, recording every mode sent. */
async function page() {
  window.history.replaceState({}, "", "/fans/");
  base = await api.fans();
  service = { modes: { cpu_fan: CURVE }, profile: "Default" };
  sent.length = 0;
  vi.spyOn(api, "fans").mockImplementation(async () => answer());
  vi.spyOn(api, "patchFanHeader").mockImplementation(async (h: string, mode: FanMode) => {
    sent.push(mode);
    service.modes[h] = mode;
    return {} as never;
  });
  await act(async () => {
    await refreshFans();
  });
  render(
    <StripSlotsProvider>
      <main className="content">
        <FansView />
      </main>
    </StripSlotsProvider>,
  );
  await screen.findByRole("radiogroup", { name: "CPU fan mode" });
  await waitFor(() => expect(pointValue()).toBe("30 °C, 30%"));
}

const pointSlider = () => screen.getByRole("slider", { name: "Point 1: 30 °C" });
const pointValue = () => pointSlider().getAttribute("aria-valuetext");
const lastSentPercent = () => [...sent].reverse().find((m) => m.mode === "curve")?.points[0]?.percent;

describe("undo and redo for the fan curve (#473 row 6)", () => {
  it("Ctrl+Z undoes, Ctrl+Shift+Z and Ctrl+Y redo, and a Redo button redoes", async () => {
    await page();
    fireEvent.keyDown(pointSlider(), { key: "ArrowUp" });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 31%"));
    await waitFor(() => expect(lastSentPercent()).toBe(31));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 30%"));
    await waitFor(() => expect(lastSentPercent()).toBe(30));

    fireEvent.keyDown(window, { key: "Z", ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 31%"));
    await waitFor(() => expect(lastSentPercent()).toBe(31));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 30%"));

    fireEvent.keyDown(window, { key: "y", ctrlKey: true });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 31%"));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 30%"));
    fireEvent.click(await screen.findByRole("button", { name: /Redo the move of point 1/ }));
    await waitFor(() => expect(pointValue()).toBe("30 °C, 31%"));
    await waitFor(() => expect(lastSentPercent()).toBe(31));
  });

  it("keeps more than ten steps: twelve edits undo all the way back", async () => {
    await page();
    for (let p = 31; p <= 42; p++) {
      fireEvent.keyDown(pointSlider(), { key: "ArrowUp" });
      await waitFor(() => expect(pointValue()).toBe(`30 °C, ${p}%`));
    }
    for (let p = 41; p >= 30; p--) {
      fireEvent.click(screen.getByRole("button", { name: "Undo the move of point 1" }));
      await waitFor(() => expect(pointValue()).toBe(`30 °C, ${p}%`));
    }
    expect(screen.queryByRole("button", { name: "Undo the move of point 1" })).toBeNull();
  });

  it("a Ctrl+Z in the percent field or with AltGr is not the curve's undo", async () => {
    await page();
    fireEvent.keyDown(pointSlider(), { key: "ArrowUp" });
    await waitFor(() => expect(pointValue()).toBe("30 °C, 31%"));
    await waitFor(() => expect(lastSentPercent()).toBe(31));

    const input = screen.getByLabelText("Point 1 percent");
    fireEvent.focus(input);
    fireEvent.keyDown(input, { key: "z", ctrlKey: true });
    fireEvent.keyDown(window, { key: "z", ctrlKey: true, altKey: true });

    expect(pointValue()).toBe("30 °C, 31%");
    expect(lastSentPercent()).toBe(31);
  });
});
