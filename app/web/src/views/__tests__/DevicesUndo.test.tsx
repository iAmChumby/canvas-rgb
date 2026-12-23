// #715: the Devices page's undo. A first-LED move and a white-balance change are steps the page
// can take back with its Undo key or Ctrl+Z; a field keeps its own Ctrl+Z; and a step whose light
// changed elsewhere is skipped and named instead of written over the newer value.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { patchSnap } from "@/lib/store";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LightView } from "@/proto/LightView";
import type { WhiteBalance } from "@/proto/WhiteBalance";
import type { WhiteBalances } from "@/proto/WhiteBalances";
import { DevicesView } from "@/views/DevicesView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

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
/** The daemon's white balances, kept across the calls of one test. */
let balances: WhiteBalances;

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
  balances = { devices: { [DEVICE.id]: NEUTRAL } };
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
  vi.spyOn(api, "getWhiteBalance").mockImplementation(async () => balances);
  // The daemon stores a neutral white balance as no entry, and leaves the device out of the
  // answer (crates/canvas-daemon/src/api/devices.rs): the mock does the same.
  vi.spyOn(api, "putWhiteBalance").mockImplementation(async (id, wb) => {
    const devices = { ...balances.devices };
    if (wb.red === NEUTRAL.red && wb.green === NEUTRAL.green && wb.blue === NEUTRAL.blue) delete devices[id];
    else devices[id] = wb;
    balances = { devices };
    return balances;
  });
  vi.spyOn(api, "deleteWhiteBalance").mockImplementation(async (id) => {
    const devices = { ...balances.devices };
    delete devices[id];
    balances = { devices };
    return balances;
  });
});

afterEach(() => {
  cleanup();
  act(() => dismissNotifications());
  vi.restoreAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null, lights: null, chains: null, status: null });
});

async function page(devices: DeviceInfo[] = [DEVICE]) {
  patchSnap({ devices, devicesTotal: devices.length, lights: [...views] });
  render(
    <>
      <StripSlotsProvider>
        <StripSlot kind="actions" />
        <DevicesView />
      </StripSlotsProvider>
      <NotifyHost />
    </>,
  );
  const cards = await screen.findAllByTestId("device-card");
  // The light's controls and the white balance are in the row's Details (#715).
  const details = screen.queryByRole("button", { name: /^Details for Undo Strip/ });
  if (details) fireEvent.click(details);
  return cards;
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

    const field = screen.getByRole("textbox", { name: "Name" });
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

const OTHER: DeviceInfo = { ...DEVICE, id: "openrgb:undo-2", name: "Other Strip", serial: "undo-2" };

/** The key of the device's Details, where its white balance is. */
const wbKey = (name: string) =>
  screen.getByRole("button", { name: new RegExp(`^Details for ${name}`) });

const openWb = (name: string) => {
  const key = wbKey(name);
  if (key.getAttribute("aria-expanded") !== "true") fireEvent.click(key);
};

describe("undo, round 2 (#715 review)", () => {
  it("Reset on one device leaves another device's step undoable", async () => {
    balances = { devices: { [DEVICE.id]: NEUTRAL, [OTHER.id]: NEUTRAL } };
    await page([DEVICE, OTHER]);

    openWb(DEVICE.name);
    let red = await screen.findByRole("slider", { name: `Red gain for ${DEVICE.name}` });
    fireEvent.keyDown(red, { key: "Home" });
    await waitFor(() => expect(api.putWhiteBalance).toHaveBeenCalledWith(DEVICE.id, { red: 0, green: 1, blue: 1 }));

    openWb(OTHER.name);
    red = await screen.findByRole("slider", { name: `Red gain for ${OTHER.name}` });
    fireEvent.keyDown(red, { key: "Home" });
    await waitFor(() => expect(api.putWhiteBalance).toHaveBeenCalledWith(OTHER.id, { red: 0, green: 1, blue: 1 }));
    await act(async () => {});

    // The one Reset on the page is the white-balance Reset of the device whose panel is open.
    openWb(DEVICE.name);
    fireEvent.click(await screen.findByRole("button", { name: "Reset white balance" }));
    await waitFor(() => expect(api.deleteWhiteBalance).toHaveBeenCalledWith(DEVICE.id));
    await act(async () => {});

    // The other device's step is still on top and still undoable: one press puts it back.
    const key = screen.getByRole("button", { name: /^Undo White balance on Other Strip/ });
    await act(async () => {
      fireEvent.click(key);
    });
    await waitFor(() =>
      expect(api.putWhiteBalance).toHaveBeenLastCalledWith(OTHER.id, { red: 1, green: 1, blue: 1 }),
    );
    // Neutral is stored as no entry, so the map may not hold the device at all.
    expect(balances.devices[OTHER.id] ?? NEUTRAL).toEqual({ red: 1, green: 1, blue: 1 });
    expect(screen.queryByRole("button", { name: /^Undo / })).toBeNull();
  });

  it("says a light is gone, not changed elsewhere, and writes nothing", async () => {
    await page();
    await press("ArrowRight");
    const patch = vi.mocked(api.lights.patch);
    const writes = patch.mock.calls.length;

    // The light leaves the page, as an unplugged device does.
    await act(async () => {
      patchSnap({ lights: [] });
    });
    await act(async () => {
      fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    });

    expect(patch.mock.calls.length).toBe(writes);
    expect(await screen.findByText(/Undo skipped: Undo Strip · Strip is no longer on this page/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Undo / })).toBeNull();
  });

  it("writes nothing for a white-balance step whose device is gone", async () => {
    await page();
    openWb(DEVICE.name);
    const red = await screen.findByRole("slider", { name: `Red gain for ${DEVICE.name}` });
    fireEvent.keyDown(red, { key: "Home" });
    await waitFor(() => expect(api.putWhiteBalance).toHaveBeenCalledWith(DEVICE.id, { red: 0, green: 1, blue: 1 }));
    await act(async () => {});

    // The device leaves the page, as an unplugged one does.
    await act(async () => {
      patchSnap({ devices: [] });
    });
    const calls = vi.mocked(api.putWhiteBalance).mock.calls.length;
    await act(async () => {
      fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    });
    expect(vi.mocked(api.putWhiteBalance).mock.calls.length).toBe(calls);
    expect(await screen.findByText(/is no longer on this page/)).toBeTruthy();
  });

  it("undoes a white balance that went back to neutral", async () => {
    // A neutral white balance is no entry in the daemon's map, so the device is out of it while
    // it is neutral: that must not read as "gone".
    await page();
    openWb(DEVICE.name);
    const red = await screen.findByRole("slider", { name: `Red gain for ${DEVICE.name}` });

    fireEvent.keyDown(red, { key: "Home" });
    await waitFor(() => expect(api.putWhiteBalance).toHaveBeenCalledWith(DEVICE.id, { red: 0, green: 1, blue: 1 }));
    fireEvent.keyDown(red, { key: "End" });
    await waitFor(() => expect(api.putWhiteBalance).toHaveBeenLastCalledWith(DEVICE.id, NEUTRAL));
    await act(async () => {});

    await act(async () => {
      fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    });
    await waitFor(() =>
      expect(api.putWhiteBalance).toHaveBeenLastCalledWith(DEVICE.id, { red: 0, green: 1, blue: 1 }),
    );
  });

  it("records no step for an LED press that changes nothing", async () => {
    views = [lightOf(0)];
    await page();
    await press("Home");
    expect(screen.queryByRole("button", { name: /^Undo / })).toBeNull();
  });

  it("records no step for a white-balance release that changes nothing", async () => {
    await page();
    openWb(DEVICE.name);
    const red = await screen.findByRole("slider", { name: `Red gain for ${DEVICE.name}` });
    // Already at 100 %: End commits the value it already has.
    fireEvent.keyDown(red, { key: "End" });
    await waitFor(() => expect(api.putWhiteBalance).toHaveBeenCalledWith(DEVICE.id, NEUTRAL));
    expect(screen.queryByRole("button", { name: /^Undo / })).toBeNull();
  });
});

describe("Not saved and undo (#715)", () => {
  it("an undo that lands clears the row's Not saved", async () => {
    await page();
    fireEvent.keyDown(screen.getByTestId("first-led-notch"), { key: "ArrowRight" });
    await screen.findByRole("button", { name: /^Undo LED 1/ });
    vi.mocked(api.lights.patch).mockRejectedValueOnce(new Error("refused"));
    const card = screen.getByTestId("device-card");
    fireEvent.click(within(card).getByRole("switch", { name: "Runs the other way" }));
    await within(card).findByText("Not saved");
    fireEvent.click(screen.getByRole("button", { name: /^Undo LED 1/ }));
    await waitFor(() => expect(within(card).queryByText("Not saved")).toBeNull());
  });
});
