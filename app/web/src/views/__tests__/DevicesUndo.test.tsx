// #715: the Devices page's undo. A first-LED move and a white-balance change are steps the page
// can take back with its Undo key or Ctrl+Z; a field keeps its own Ctrl+Z; and a step whose light
// changed elsewhere is skipped and named instead of written over the newer value.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { patchSnap } from "@/lib/store";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LightView } from "@/proto/LightView";
import type { WhiteBalance } from "@/proto/WhiteBalance";
import type { WhiteBalances } from "@/proto/WhiteBalances";
import { DevicesView } from "@/views/DevicesView";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, prefetch: () => {} }),
  usePathname: () => "/devices/",
}));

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
  if (!("PointerEvent" in window)) {
    class PE extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
  const captured = new Set<number>();
  Element.prototype.setPointerCapture = (id: number) => void captured.add(id);
  Element.prototype.releasePointerCapture = (id: number) => void captured.delete(id);
  Element.prototype.hasPointerCapture = (id: number) => captured.has(id);
});

const NEUTRAL: WhiteBalance = { red: 1, green: 1, blue: 1 };

const DEVICE: DeviceInfo = {
  id: "openrgb:undo-1",
  name: "Undo Strip",
  vendor: "Fake",
  kind: "led_strip",
  adapter: "openrgb",
  adapter_index: 0,
  serial: "undo-1",
  location: "",
  connected: true,
  zones: [{ index: 0, name: "Strip", kind: { type: "linear" }, led_count: 8, min_leds: 8, max_leds: 8, resizable: false }],
};

/** The page's copy of the lights: a patch lands here the way the daemon would keep it. */
let views: LightView[];

function lightOf(firstLed?: number): LightView {
  return {
    light: {
      id: `${DEVICE.id}#z0`,
      device_id: DEVICE.id,
      zone_index: 0,
      leds: { start: 0, count: 8 },
      arrangement: "strip",
      reversed: false,
      first_led: firstLed,
    },
    led_count: 8,
    connected: true,
    label: `${DEVICE.name} · Strip`,
  };
}

beforeEach(() => {
  views = [lightOf(2)];
  patchSnap({
    devices: [DEVICE],
    devicesTotal: 1,
    devicesError: null,
    lights: [...views],
    chains: [],
    status: null,
    statusError: null,
  });
  vi.spyOn(api.lights, "list").mockImplementation(async () => ({ lights: [...views] }));
  vi.spyOn(api.lights, "patch").mockImplementation(async (id, body) => {
    views = views.map((v) =>
      v.light.id === id ? { ...v, light: { ...v.light, first_led: body.first_led ?? v.light.first_led } } : v,
    );
    return views[0]!;
  });
  vi.spyOn(api, "identify").mockResolvedValue({ ok: true } as never);
  vi.spyOn(api, "getWhiteBalance").mockResolvedValue({ devices: { [DEVICE.id]: NEUTRAL } } as WhiteBalances);
  vi.spyOn(api, "putWhiteBalance").mockImplementation(async (id, wb) => ({ devices: { [id]: wb } }) as WhiteBalances);
  vi.spyOn(api, "deleteWhiteBalance").mockResolvedValue({ devices: {} } as WhiteBalances);
});

afterEach(() => {
  cleanup();
  act(() => dismissNotifications());
  vi.restoreAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null, lights: null, chains: null, status: null });
});

async function page() {
  render(
    <>
      <DevicesView />
      <NotifyHost />
    </>,
  );
  return screen.findByTestId("device-card");
}

const notch = () => screen.getByTestId("first-led-notch");
const press = async (key: string) => {
  await act(async () => {
    fireEvent.keyDown(notch(), { key });
  });
};

describe("undo on Devices (#715)", () => {
  it("Ctrl+Z puts back the LED 1 the drag moved", async () => {
    await page();
    expect(notch().getAttribute("aria-valuenow")).toBe("3");

    await press("ArrowRight");
    expect(api.lights.patch).toHaveBeenLastCalledWith(`${DEVICE.id}#z0`, { first_led: 3 });

    await act(async () => {
      fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    });
    await waitFor(() => expect(api.lights.patch).toHaveBeenLastCalledWith(`${DEVICE.id}#z0`, { first_led: 2 }));
    expect(views[0]!.light.first_led).toBe(2);
  });

  it("names the change on its Undo key, and the key takes it back", async () => {
    await page();
    await press("ArrowRight");

    const key = screen.getByRole("button", { name: /^Undo LED 1 on Undo Strip/ });
    await act(async () => {
      fireEvent.click(key);
    });
    await waitFor(() => expect(api.lights.patch).toHaveBeenLastCalledWith(`${DEVICE.id}#z0`, { first_led: 2 }));
    // The stack is spent: the key goes.
    expect(screen.queryByRole("button", { name: /^Undo / })).toBeNull();
  });

  it("yields Ctrl+Z to the name field", async () => {
    await page();
    await press("ArrowRight");
    const patch = vi.mocked(api.lights.patch);
    const before = patch.mock.calls.length;

    fireEvent.click(screen.getByRole("button", { name: /^Rename / }));
    const field = screen.getByRole("textbox", { name: /^Name for / });
    await act(async () => {
      fireEvent.keyDown(field, { key: "z", ctrlKey: true });
    });
    expect(patch.mock.calls.length).toBe(before);
  });

  it("skips a step whose light changed elsewhere, and says so", async () => {
    await page();
    await press("ArrowRight");
    // Another window moves the same light.
    views = [{ ...views[0]!, light: { ...views[0]!.light, first_led: 5 } }];
    await act(async () => {
      patchSnap({ lights: [...views] });
    });

    await act(async () => {
      fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    });
    expect(api.lights.patch).not.toHaveBeenLastCalledWith(`${DEVICE.id}#z0`, { first_led: 2 });
    expect(await screen.findByText(/Undo skipped: LED 1 on Undo Strip .* changed elsewhere/)).toBeTruthy();
    expect(views[0]!.light.first_led).toBe(5);
  });

  it("takes back a white-balance change too", async () => {
    await page();
    fireEvent.click(screen.getByRole("button", { name: `White balance for ${DEVICE.name}` }));
    const red = await screen.findByRole("slider", { name: `Red gain for ${DEVICE.name}` });
    fireEvent.keyDown(red, { key: "Home" });
    await waitFor(() =>
      expect(api.putWhiteBalance).toHaveBeenCalledWith(DEVICE.id, { red: 0, green: 1, blue: 1 }),
    );
    // The key listener is a passive effect: let the render that recorded the step register it.
    await act(async () => {});

    await act(async () => {
      fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    });
    await waitFor(() =>
      expect(api.putWhiteBalance).toHaveBeenLastCalledWith(DEVICE.id, { red: 1, green: 1, blue: 1 }),
    );
  });
});
