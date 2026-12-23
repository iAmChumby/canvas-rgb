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

import { ApiFailure } from "@/lib/errors";
import { requestNavigation } from "@/lib/navigationGuard";
import { listenForWindowClose } from "@/lib/windowClose";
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

  /** The page stops for `ms` (the browser's leave prompt is up): the clock moves, no timer runs. */
  const hold = (ms: number) => act(() => void vi.setSystemTime(Date.now() + ms));
  const gone = () => new ApiFailure(409, "conflict", "this chain setup session is not open any more");
  const slider = () => screen.getByRole("slider").getAttribute("aria-valuenow");
  const lastLight = () => api.chains.light.mock.calls.at(-1)?.[2] as { session: string; runs: unknown };
  const toSeven = async () => {
    await answer();
    for (let i = 0; i < 6; i++) fireEvent.keyDown(screen.getByRole("slider"), { key: "ArrowRight" });
    await flush(100);
  };

  it.each([7000, 15000, 58000])("a session lost to a %d ms hold is taken again at the same step", async (ms) => {
    await toSeven();
    const lit = lastLight().runs;
    api.chains.light.mockRejectedValueOnce(gone());
    api.chains.start.mockResolvedValueOnce({ session: "s2", restore_to: 120, raised_to: 300 });
    hold(ms);
    await flush(2500);
    expect(screen.queryByText("JARGB 1 did not answer.")).toBeNull();
    expect(slider()).toBe("7");
    expect(api.chains.start).toHaveBeenCalledTimes(2);
    expect(lastLight()).toEqual({ session: "s2", runs: lit });
  });

  it("a hold past the timeout does not take a session another editor holds", async () => {
    await toSeven();
    api.chains.light.mockRejectedValue(gone());
    api.chains.start.mockRejectedValue(new ApiFailure(409, "conflict", "a chain setup is already open"));
    hold(7000);
    await flush(9000);
    expect(screen.getByText("JARGB 1 did not answer.")).toBeTruthy();
    expect(api.chains.start).toHaveBeenCalledTimes(2);
    expect(api.chains.cancel).not.toHaveBeenCalled();
  });

  it("a 409 while the page was running is today's error, with no new session", async () => {
    await toSeven();
    api.chains.light.mockRejectedValue(gone());
    await flush(2500);
    expect(screen.getByText("JARGB 1 did not answer.")).toBeTruthy();
    expect(api.chains.start).toHaveBeenCalledTimes(1);
  });

  it("Save pressed straight after a hold saves on a new session", async () => {
    await answer();
    await press("Next");
    await press("Next");
    api.chains.commit.mockRejectedValueOnce(gone());
    api.chains.start.mockResolvedValueOnce({ session: "s2", restore_to: 120, raised_to: 300 });
    hold(7000);
    await press("Save");
    await flush(100);
    expect(api.chains.commit).toHaveBeenLastCalledWith(DEVICE, 1, expect.objectContaining({ session: "s2" }));
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy();
  });

  it("a hidden tab's once-a-minute timer ends the flow instead of reopening it", async () => {
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await toSeven();
    api.chains.light.mockRejectedValue(gone());
    for (let i = 0; i < 10; i++) {
      hold(58000);
      await flush(2000);
    }
    expect(api.chains.start).toHaveBeenCalledTimes(1);
    expect(screen.getByText("JARGB 1 did not answer.")).toBeTruthy();
    vi.restoreAllMocks();
  });

  it("a Save refused after a hold in a hidden tab does not reopen", async () => {
    await answer();
    await press("Next");
    await press("Next");
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    api.chains.commit.mockRejectedValueOnce(gone());
    hold(7000);
    await press("Save");
    await flush(100);
    expect(api.chains.start).toHaveBeenCalledTimes(1);
    expect(screen.getByText("JARGB 1 did not answer.")).toBeTruthy();
    vi.restoreAllMocks();
  });

  it("a Save and a light call both refused after a hold share one new session", async () => {
    await answer();
    await press("Next");
    await press("Next");
    let refuse: (e: unknown) => void = () => {};
    api.chains.commit.mockReturnValueOnce(new Promise((_, no) => (refuse = no)));
    api.chains.light.mockRejectedValueOnce(gone());
    api.chains.start.mockResolvedValueOnce({ session: "s2", restore_to: 120, raised_to: 300 });
    hold(7000);
    await press("Save");
    await flush(2500);
    expect(api.chains.start).toHaveBeenCalledTimes(2);
    await act(async () => refuse(gone()));
    await flush(100);
    expect(api.chains.commit).toHaveBeenLastCalledWith(DEVICE, 1, expect.objectContaining({ session: "s2" }));
    expect(api.chains.cancel).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy();
  });

  it("while a refused Save waits for its new session nothing is said to be sent", async () => {
    await answer();
    await press("Next");
    await press("Next");
    api.chains.commit.mockRejectedValueOnce(gone());
    api.chains.start.mockReturnValueOnce(new Promise(() => {}));
    hold(7000);
    await press("Save");
    await press("Later");
    expect(question()?.textContent).toContain("are not saved");
    expect(question()?.textContent).not.toContain("was sent");
  });

  it("on the error screen the question does not promise to put the lights back", async () => {
    await toSeven();
    api.chains.light.mockRejectedValue(gone());
    await flush(2500);
    await press("Later");
    expect(question()?.textContent).toContain("are not saved");
    expect(question()?.textContent).not.toContain("lights go back");
  });

  it("while the save is out the question does not say the answers are not saved", async () => {
    await answer();
    await press("Next");
    await press("Next");
    let land: (v: unknown) => void = () => {};
    api.chains.commit.mockReturnValueOnce(new Promise((r) => (land = r)));
    await press("Save");
    await press("Later");
    expect(question()?.textContent).toContain("may still finish");
    expect(question()?.textContent).not.toContain("not saved");
    await act(async () => land({ lights: [], final_leds: 1 }));
    await flush(100);
    expect(question()).toBeNull();
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy();
  });

  it("the setup is not modal while the question is over it", async () => {
    await answer();
    const flow = screen.getByRole("dialog", { name: "Light setup" });
    expect(flow.getAttribute("aria-modal")).toBe("true");
    await press("Later");
    expect(flow.getAttribute("aria-modal")).toBeNull();
    await press("Stay in setup");
    expect(flow.getAttribute("aria-modal")).toBe("true");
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
    expect(onLater).toHaveBeenCalledTimes(1);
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
    expect(onLater).toHaveBeenCalledTimes(1);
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

// The installed app's window (#889): the shell destroys it, which runs neither `beforeunload` nor
// `pagehide`, so the page ends its own session before it lets the window go.
describe("closing the app's window during the header setup", () => {
  let ask: () => void;
  const invoke = vi.fn(async () => null);

  beforeEach(async () => {
    vi.useFakeTimers();
    for (const fn of Object.values(api.chains)) fn.mockReset();
    api.chains.start.mockResolvedValue({ session: "s1", restore_to: 120, raised_to: 300 });
    api.chains.light.mockResolvedValue({ ok: true });
    api.chains.cancel.mockResolvedValue({ ok: true });
    api.chains.list.mockResolvedValue({ chains: [] });
    api.lights.list.mockResolvedValue({ lights: [] });
    window.localStorage.clear();
    invoke.mockClear();
    window.__TAURI__ = {
      core: { invoke },
      event: {
        listen: async (_event, handler) => {
          ask = () => handler({ payload: { ask: 1 } });
          return () => undefined;
        },
      },
    };
    await listenForWindowClose();
  });

  afterEach(() => {
    cleanup();
    delete window.__TAURI__;
    vi.useRealTimers();
  });

  const close = async () => {
    await act(async () => {
      ask();
      await vi.advanceTimersByTimeAsync(20);
    });
  };
  const cancels = () => api.chains.cancel.mock.calls;
  const goes = () => invoke.mock.calls.filter((c) => (c as unknown[])[1] && !(c as unknown as [string, { held: boolean }])[1].held);

  it("with nothing answered, puts the lights back and goes at once", async () => {
    await show();
    await press("Start");
    await close();
    expect(question()).toBeNull();
    expect(cancels()).toEqual([[DEVICE, 1, { session: "s1" }, { keepalive: true }]]);
    expect(goes()).toHaveLength(1);
  });

  it("with an answer, asks and keeps the lights until Leave setup", async () => {
    await answer();
    await close();
    expect(question()).toBeTruthy();
    expect(cancels()).toHaveLength(0);
    expect(goes()).toHaveLength(0);
    await press("Leave setup");
    await flush(50);
    expect(cancels()).toHaveLength(1);
    expect(goes()).toHaveLength(1);
  });

  it("Stay in setup keeps the window and the session", async () => {
    await answer();
    await close();
    await press("Stay in setup");
    await flush(3000);
    expect(cancels()).toHaveLength(0);
    expect(goes()).toHaveLength(0);
  });
});

describe("closing the app's window while the setup is saving", () => {
  it("goes on closing once the save has landed", async () => {
    vi.useFakeTimers();
    for (const fn of Object.values(api.chains)) fn.mockReset();
    api.chains.start.mockResolvedValue({ session: "s1", restore_to: 120, raised_to: 300 });
    api.chains.light.mockResolvedValue({ ok: true });
    api.chains.cancel.mockResolvedValue({ ok: true });
    api.chains.list.mockResolvedValue({ chains: [] });
    api.lights.list.mockResolvedValue({ lights: [] });
    let land: (v: unknown) => void = () => {};
    api.chains.commit.mockReturnValue(new Promise((r) => (land = r)));
    window.localStorage.clear();
    let ask: () => void = () => {};
    const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => null);
    window.__TAURI__ = {
      core: { invoke },
      event: {
        listen: async (_event, handler) => {
          ask = () => handler({ payload: { ask: 1 } });
          return () => undefined;
        },
      },
    };
    await listenForWindowClose();
    const goes = () => invoke.mock.calls.filter((c) => c[1]?.held === false);

    await answer();
    for (let i = 0; i < 6 && screen.queryByRole("button", { name: /^Save/ }) === null; i++) await press("Next");
    await press("Save");
    await act(async () => {
      ask();
      await vi.advanceTimersByTimeAsync(20);
    });
    expect(screen.getByRole("alertdialog", { name: "Leave the setup" })).toBeTruthy();
    expect(goes()).toHaveLength(0);
    await act(async () => {
      land({ lights: [], final_leds: 1 });
      await vi.advanceTimersByTimeAsync(100);
    });
    expect(goes()).toHaveLength(1);
    cleanup();
    delete window.__TAURI__;
    vi.useRealTimers();
  });
});
