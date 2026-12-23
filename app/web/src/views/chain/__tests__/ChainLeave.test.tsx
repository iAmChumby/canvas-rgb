// Leaving the ARGB header setup halfway asks first (#473): a half-finished setup cannot be saved,
// so the question has two keys, stay and leave. The daemon is the mocked chain routes: what is
// checked is what the person sees and which calls move their lights.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const { api } = vi.hoisted(() => ({
  api: {
    chains: { list: vi.fn(), start: vi.fn(), light: vi.fn(), cancel: vi.fn(), empty: vi.fn(), commit: vi.fn() },
    lights: { list: vi.fn() },
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

import { requestNavigation } from "@/lib/navigationGuard";
import type { ChainView } from "@/proto/ChainView";
import { ChainSetup } from "@/views/chain/ChainSetup";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

const DEVICE = "openrgb:A1B2C3D4E5F6";
const CHAIN: ChainView = {
  device_id: DEVICE,
  device_name: "MSI MYSTIC LIGHT",
  zone_index: 1,
  zone_name: "JARGB 1",
  state: "not_set_up",
  leds: 0,
  min_leds: 0,
  max_leds: 300,
  parts: [],
};

const onClose = vi.fn();
const onLater = vi.fn();

async function flush(ms = 0): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function press(name: string): Promise<void> {
  const key = screen.getByRole("button", { name });
  await act(async () => {
    key.focus();
    fireEvent.click(key);
    await vi.advanceTimersByTimeAsync(20);
  });
}

async function escape(): Promise<void> {
  await act(async () => {
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    await vi.advanceTimersByTimeAsync(20);
  });
}

async function show() {
  render(<ChainSetup chain={CHAIN} onClose={onClose} onLater={onLater} />);
  await flush();
}

/** Start, then the first answer: the count of orange lights. Stops on the length step. */
async function answer(): Promise<void> {
  await show();
  await press("Start");
  await press("Next");
  expect(screen.getByRole("slider")).toBeTruthy();
}

const question = () => screen.queryByRole("alertdialog", { name: "Leave the setup" });

describe("leaving the header setup halfway", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    for (const fn of Object.values(api.chains)) fn.mockReset();
    onClose.mockReset();
    onLater.mockReset();
    api.chains.start.mockResolvedValue({ session: "s1", restore_to: 120, raised_to: 300 });
    api.chains.light.mockResolvedValue({ ok: true });
    api.chains.cancel.mockResolvedValue({ ok: true });
    api.chains.commit.mockResolvedValue({ lights: [], final_leds: 1 });
    api.chains.list.mockResolvedValue({ chains: [] });
    api.lights.list.mockResolvedValue({ lights: [] });
    window.localStorage.clear();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it.each([
    ["on the introduction", async () => {}],
    ["on the first question, before an answer", async () => press("Start")],
  ])("Later %s leaves without a question", async (_, walk) => {
    await show();
    await walk();
    await press("Later");
    expect(question()).toBeNull();
    expect(onLater).toHaveBeenCalledTimes(1);
  });

  it("a finished setup is left without a question", async () => {
    await answer();
    await press("Next");
    await press("Next");
    await press("Save");
    await escape();
    expect(question()).toBeNull();
    expect(onClose).toHaveBeenCalled();
  });

  it("Later asks, and the keyboard is on the key that stays", async () => {
    await answer();
    await press("Later");
    expect(question()?.textContent).toContain("Your answers for JARGB 1 are not saved");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Stay in setup" }));
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
    expect(api.chains.cancel).not.toHaveBeenCalled();
    expect(onLater).not.toHaveBeenCalled();
  });

  it("the flow's own keys are dead behind the question", async () => {
    await answer();
    await press("Later");
    act(() => {
      fireEvent.keyDown(window, { key: "n", altKey: true });
    });
    expect(screen.getByRole("slider")).toBeTruthy();
  });

  it("Stay returns to the same step, answer and focus, with the session still lit", async () => {
    await answer();
    const slider = screen.getByRole("slider");
    act(() => slider.focus());
    fireEvent.keyDown(slider, { key: "ArrowRight" });
    expect(slider.getAttribute("aria-valuenow")).toBe("2");
    await escape();
    await press("Stay in setup");
    await flush(5000);
    expect(question()).toBeNull();
    expect(screen.getByRole("slider").getAttribute("aria-valuenow")).toBe("2");
    expect(document.activeElement).toBe(slider);
    expect(api.chains.cancel).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(api.chains.light.mock.calls.length).toBeGreaterThan(1);
  });

  it("Escape on the question stays", async () => {
    await answer();
    await escape();
    expect(question()).not.toBeNull();
    await escape();
    expect(question()).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    expect(api.chains.cancel).not.toHaveBeenCalled();
  });

  it.each([
    ["Later", () => press("Later"), onLater],
    ["Escape", escape, onClose],
  ])("%s then Leave puts the lights back once and closes", async (_, way, closed) => {
    await answer();
    await way();
    await press("Leave setup");
    await flush(50);
    expect(api.chains.cancel).toHaveBeenCalledTimes(1);
    expect(api.chains.cancel).toHaveBeenCalledWith(DEVICE, 1, { session: "s1" });
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it("a page change (rail, palette, tray) waits for the answer", async () => {
    await answer();
    const go = vi.fn();
    act(() => {
      requestNavigation(go);
    });
    await flush();
    expect(go).not.toHaveBeenCalled();
    await press("Stay in setup");
    expect(go).not.toHaveBeenCalled();
    act(() => {
      requestNavigation(go);
    });
    await flush();
    await press("Leave setup");
    await flush(50);
    expect(go).toHaveBeenCalledTimes(1);
    expect(api.chains.cancel).toHaveBeenCalledTimes(1);
  });

  it("the browser's Back asks and keeps the flow", async () => {
    await answer();
    await act(async () => {
      window.history.back();
      await vi.advanceTimersByTimeAsync(50);
    });
    expect(question()).not.toBeNull();
    expect(api.chains.cancel).not.toHaveBeenCalled();
    await press("Leave setup");
    await flush(50);
    expect(api.chains.cancel).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closing the window warns, and the lights stay until the page really goes", async () => {
    await answer();
    const event = new Event("beforeunload", { cancelable: true });
    act(() => {
      window.dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(true);
    expect(api.chains.cancel).not.toHaveBeenCalled();
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });
    expect(api.chains.cancel).toHaveBeenCalledWith(DEVICE, 1, { session: "s1" }, { keepalive: true });
  });
});
