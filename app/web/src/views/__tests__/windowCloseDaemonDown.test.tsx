// The class rule of #889: a window that holds its close must never be trapped. Every page with a
// leave question is left here with every daemon call failing, and some key in (or after) its
// question has to end in the shell being told to close. The pages are filled by the demo backend
// first; then the daemon goes down.

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { patchSnap, refreshAll } from "@/lib/store";
import { listenForWindowClose } from "@/lib/windowClose";
import { SAMPLE_SOURCE } from "@/lib/demoEffects";
import type { ChainView } from "@/proto/ChainView";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LightView } from "@/proto/LightView";
import type { Pattern } from "@/proto/Pattern";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { cleanupHistory, waitForEditorGuard, waitForStackGuard } from "@/test/historyGuard";
import { editorContent, pressEditCode } from "@/test/editor";
import { ChainSetup } from "@/views/chain/ChainSetup";
import { DisplaysView } from "@/views/DisplaysView";
import { EffectsView } from "@/views/EffectsView";
import { PatternEditor } from "@/views/patterns/PatternEditor";
import { PeripheralsView } from "@/views/PeripheralsView";
import { ORDER_KEY } from "@/views/patterns/useLightOrder";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), prefetch: vi.fn(), back: vi.fn() }),
  usePathname: () => "/effects/",
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The demo builds its state once, from the first address it sees.
const STATE = "state=html,complete,stack";

beforeAll(() => {
  window.history.replaceState({}, "", `/effects/?${STATE}`);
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
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
  if (!("PointerEvent" in window)) (window as unknown as { PointerEvent: unknown }).PointerEvent = MouseEvent;
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
  Range.prototype.getClientRects = (() =>
    ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList) as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = (() =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect) as typeof Range.prototype.getBoundingClientRect;
});

afterEach(() => {
  cleanupHistory();
  delete window.__TAURI__;
  vi.restoreAllMocks();
  window.localStorage.clear();
});

const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => null);
let ask: () => void;
let asked = 0;

/** The daemon stops answering: every call of the client fails from here. */
function daemonDown(node: Record<string, unknown> = api as unknown as Record<string, unknown>): void {
  for (const [key, value] of Object.entries(node)) {
    if (typeof value === "function") node[key] = vi.fn(() => Promise.reject(new Error("the daemon is down")));
    else if (value !== null && typeof value === "object") daemonDown(value as Record<string, unknown>);
  }
}

const wait = () => act(() => new Promise<void>((r) => setTimeout(r, 100)));
const closed = () =>
  invoke.mock.calls.some((c) => c[0] === "editor_close_answer" && c[1]?.held === false);

/** A real client, put back after each test. */
const saved = Object.entries(api).map(([k, v]) => [k, typeof v === "object" ? { ...v } : v] as const);
afterEach(() => {
  for (const [k, v] of saved) {
    const target = api as unknown as Record<string, unknown>;
    if (typeof v === "object") Object.assign(target[k] as object, v);
    else target[k] = v;
  }
});

/** Listens as the shell's page does, with a shell that only records the answers. */
async function shell(): Promise<void> {
  invoke.mockClear();
  window.__TAURI__ = {
    core: { invoke },
    event: {
      listen: async (_event, handler) => {
        ask = () => handler({ payload: { ask: ++asked } });
        return () => undefined;
      },
    },
  };
  await listenForWindowClose();
}

/** The window's X. */
async function pressX(): Promise<void> {
  act(() => ask());
  await wait();
}

/** Presses the key of that name: the question's own while it is up (a page has a Save too). */
async function press(name: RegExp | string): Promise<boolean> {
  const question = screen.queryByRole("alertdialog", { name: "Unsaved changes" });
  const keys = question ? within(question).queryAllByRole("button", { name }) : screen.queryAllByRole("button", { name });
  expect(keys.length).toBeLessThan(2);
  const key = keys[0];
  if (!key) return false;
  fireEvent.click(key);
  await wait();
  return true;
}

/** X, then the keys that let go, until the shell is told to close. */
async function leaveByTheQuestion(): Promise<void> {
  await pressX();
  for (const name of [/^Discard$/, /^Leave setup$/, /^Leave anyway$/]) {
    if (!closed()) await press(name);
  }
  expect(closed()).toBe(true);
}

/**
 * Takes the daemon down and leaves by the question. With `saveFirst` the question's Save is tried
 * first, fails, and X is pressed again: a failed save must not take the way out with it.
 */
async function closeWithDaemonDown(saveFirst: boolean): Promise<void> {
  await shell();
  daemonDown();
  await pressX();
  expect(closed()).toBe(false);
  if (saveFirst && (await press(/^Save$/))) expect(closed()).toBe(false);
  await leaveByTheQuestion();
}

async function effects(address: string) {
  window.history.replaceState({}, "", address);
  await refreshAll();
  render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <StripSlot kind="actions" />
      <EffectsView />
    </StripSlotsProvider>,
  );
}

const framed = (view: React.ReactNode) =>
  render(
    <StripSlotsProvider>
      <StripSlot kind="actions" />
      {view}
    </StripSlotsProvider>,
  );

const fanLight = {
  light: { id: "fake:a#z0", device_id: "fake:a", zone_index: 0, arrangement: "ring", reversed: false },
  led_count: 8,
  connected: true,
  label: "Fan 1",
} as unknown as LightView;

/** The pattern editor on one fan, whose light takes writes until the daemon goes down. */
function pattern(light: LightView = fanLight) {
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
    left: 0, top: 0, width: 400, height: 400, right: 400, bottom: 400, x: 0, y: 0, toJSON() {},
  } as DOMRect);
  const device = {
    id: "fake:a",
    name: "fake:a",
    zones: [{ index: 0, name: "zone0", kind: { type: "linear" }, led_count: 8, min_leds: 8, max_leds: 8 }],
    connected: true,
  } as unknown as DeviceInfo;
  vi.spyOn(api.lights, "patch").mockImplementation(async (_id, patch) => ({
    ...light,
    light: { ...light.light, ...patch } as LightView["light"],
  }));
  vi.spyOn(api.lights, "list").mockResolvedValue({ lights: [light] });
  patchSnap({ lights: [light], devices: [device] });
  const doc: Pattern = {
    id: "pattern:Fan",
    built_on: { led_count: 8, arrangement: "ring" },
    frames: [{ colors: Array.from({ length: 8 }, () => "#000000"), hold: 0 }],
    motion: { type: "none" },
  };
  const onCancel = vi.fn();
  const onSave = vi.fn(() => Promise.reject(new Error("the daemon is down")));
  render(<PatternEditor pattern={doc} onSave={onSave} onCancel={onCancel} />);
  return { onCancel };
}

/** The ways out that failed for the pattern editor in review (#889). */
describe("the pattern editor's way out with the daemon down", () => {
  const moveFirstLed = async () => {
    await act(async () => {
      fireEvent.keyDown(screen.getByTestId("first-led-notch"), { key: "ArrowRight" });
    });
    await wait();
  };

  it("is still there after a failed Save", async () => {
    pattern();
    await moveFirstLed();
    await shell();
    daemonDown();
    await pressX();
    await press(/^Save$/);
    await leaveByTheQuestion();
  });

  it("is still there after a failed shape change", async () => {
    pattern();
    await moveFirstLed();
    await shell();
    daemonDown();
    await act(async () => {
      fireEvent.click(screen.getByRole("radio", { name: "Line" }));
    });
    await wait();
    await leaveByTheQuestion();
  });

  it("does not offer to leave when only Put it back failed, and Try again does not leave", async () => {
    window.localStorage.setItem(
      ORDER_KEY,
      JSON.stringify({
        "fake:a#z0": {
          original: { arrangement: "ring", first_led: 0, reversed: false },
          last: { arrangement: "ring", first_led: 2, reversed: false },
        },
      }),
    );
    const { onCancel } = pattern({ ...fanLight, light: { ...fanLight.light, first_led: 2 } });
    await wait();
    await press("Fill all");
    daemonDown();
    await press("Put the LED order back");
    expect(screen.queryByRole("button", { name: "Leave anyway" })).toBeNull();
    expect(await press("Try putting the light back again")).toBe(true);
    expect(onCancel).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Leave anyway" })).toBeNull();
  });

  it("asks again after the person goes on painting over a stopped leave", async () => {
    pattern();
    await moveFirstLed();
    await shell();
    daemonDown();
    await pressX();
    await press(/^Discard$/);
    expect(screen.getByRole("button", { name: "Leave anyway" })).toBeTruthy();
    await press("Fill all");
    expect(screen.queryByRole("button", { name: "Leave anyway" })).toBeNull();
    await pressX();
    expect(screen.getByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    expect(closed()).toBe(false);
  });
});

describe.each([
  ["Discard", false],
  ["Save, then Discard", true],
])("closing the window with the daemon down: %s", (_name, saveFirst) => {
  it("leaves the effect code editor", async () => {
    await effects(`/effects/?${STATE}`);
    fireEvent.click(await screen.findByRole("button", { name: "Sample HTML" }));
    await pressEditCode();
    const content = await editorContent();
    content.focus();
    fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { getData: () => `${SAMPLE_SOURCE}<!-- edit -->` } });
    });
    await waitForEditorGuard();
    await closeWithDaemonDown(saveFirst);
  });

  it("leaves the stack builder", async () => {
    await effects(`/effects/?stack=Sunset%20glow&${STATE}`);
    await screen.findByTestId("stack-builder");
    fireEvent.click(await screen.findByRole("button", { name: /(Hide|Show) Sparkles/ }));
    await waitForStackGuard();
    await closeWithDaemonDown(saveFirst);
  });

  it("leaves the pattern editor after its light restore fails", async () => {
    pattern();
    await act(async () => {
      fireEvent.keyDown(screen.getByTestId("first-led-notch"), { key: "ArrowRight" });
    });
    await wait();
    await closeWithDaemonDown(saveFirst);
  });

  it("leaves Displays", async () => {
    await refreshAll();
    framed(<DisplaysView />);
    fireEvent.click(await screen.findByRole("radio", { name: "°F" }));
    await wait();
    await closeWithDaemonDown(saveFirst);
  });

  it("leaves Peripherals", async () => {
    // The demo keeps writes off: a mouse that takes them, so there is an edit to lose.
    const info = {
      id: "x6:one", name: "Test Mouse", vendor: "Attack Shark", kind: "mouse" as const,
      adapter: "attack-shark-x6", serial: "", location: "", connected: true, settings_rev: 0,
    };
    vi.spyOn(api, "peripherals").mockResolvedValue({ peripherals: [info] });
    vi.spyOn(api, "peripheral").mockResolvedValue({
      info,
      schema: {
        device: info.id,
        kind: "mouse",
        sections: [{ id: "s", title: "Sensor", properties: [
          { key: "rate", label: "Polling rate", kind: { type: "choice", options: ["500", "1000"], default: "500" } },
        ] }],
        read_only: [],
        unreported: [],
      },
      values: { rate: { type: "choice", value: "500" } },
      access: { reads: true, writes: true },
      problem: null,
    } as never);
    vi.spyOn(api, "peripheralRead").mockResolvedValue({ stage: "idle", done: 0, total: 0 } as never);
    framed(<PeripheralsView />);
    fireEvent.click(await screen.findByRole("radio", { name: "1000" }));
    await wait();
    await closeWithDaemonDown(saveFirst);
  });

  it("leaves the ARGB header setup", async () => {
    vi.spyOn(api.chains, "start").mockResolvedValue({ session: "s1", restore_to: 120, raised_to: 300 });
    vi.spyOn(api.chains, "light").mockResolvedValue({ ok: true } as never);
    const chain: ChainView = {
      device_id: "openrgb:A1B2C3D4E5F6",
      device_name: "MSI MYSTIC LIGHT",
      zone_index: 1,
      zone_name: "JARGB 1",
      state: "not_set_up",
      leds: 0,
      min_leds: 0,
      max_leds: 300,
      parts: [],
    };
    render(<ChainSetup chain={chain} onClose={vi.fn()} onLater={vi.fn()} />);
    for (const name of ["Start", "Next"]) fireEvent.click(await screen.findByRole("button", { name }));
    await waitFor(() => expect(screen.getByRole("slider")).toBeTruthy());
    await closeWithDaemonDown(saveFirst);
  });
});
