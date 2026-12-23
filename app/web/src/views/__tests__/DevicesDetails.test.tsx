// The Details a row opens, and Blink (#715).

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { patchSnap } from "@/lib/store";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LightView } from "@/proto/LightView";
import type { WhiteBalances } from "@/proto/WhiteBalances";
import type { ZoneInfo } from "@/proto/ZoneInfo";
import { DevicesView } from "@/views/DevicesView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The help links and the rail use the router; the page itself never navigates in these tests.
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
  // jsdom has no PointerEvent and no pointer capture; a MouseEvent carries clientX just as well.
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
  HTMLElement.prototype.setPointerCapture = (id: number) => void captured.add(id);
  HTMLElement.prototype.releasePointerCapture = (id: number) => void captured.delete(id);
  HTMLElement.prototype.hasPointerCapture = (id: number) => captured.has(id);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null, lights: null, chains: null, status: null });
});

function zone(index: number, name: string, kind: ZoneInfo["kind"], leds: number): ZoneInfo {
  return { index, name, kind, led_count: leds, min_leds: leds, max_leds: leds, resizable: false };
}

function device(over: Partial<DeviceInfo> = {}): DeviceInfo {
  return {
    id: "openrgb:strip-1",
    name: "Arctic Liquid Freezer III",
    vendor: "Arctic",
    kind: "other",
    adapter: "openrgb",
    adapter_index: 9,
    serial: "strip-1",
    location: "HID: 0x75",
    connected: true,
    zones: [zone(0, "Strip", { type: "linear" }, 60)],
    ...over,
  };
}

function lightOf(d: DeviceInfo, over: Partial<LightView["light"]> = {}): LightView {
  const leds = d.zones[0]?.led_count ?? 60;
  return {
    light: {
      id: `${d.id}#z0`,
      device_id: d.id,
      zone_index: 0,
      leds: { start: 0, count: leds },
      arrangement: "strip",
      reversed: false,
      ...over,
    },
    led_count: leds,
    connected: true,
    label: `${d.name} · ${d.zones[0]?.name ?? "Strip"}`,
  };
}

/** Puts a snapshot in the store and draws the page over it. */
async function show(devices: DeviceInfo[], lights: LightView[] = []): Promise<void> {
  patchSnap({
    devices,
    devicesTotal: devices.length,
    devicesError: null,
    lights,
    chains: [],
    status: null,
    statusError: null,
  });
  render(<DevicesView />);
  if (devices.length > 0) await screen.findAllByTestId("device-card");
}

/** A device's Details key. */
const key = (d: DeviceInfo) => screen.getByRole("button", { name: `Details for ${d.name}` });
const panels = () => screen.queryAllByRole("region", { name: /^Details for / });

describe("a row's Details (#715)", () => {
  const two = () => [device(), device({ id: "openrgb:two", name: "Second Strip", serial: "two" })] as const;

  it("opens one at a time, and Escape closes it and gives the key the focus", async () => {
    const [a, b] = two();
    await show([a, b], [lightOf(a), lightOf(b)]);
    expect(panels()).toEqual([]);

    fireEvent.click(key(a));
    fireEvent.click(key(b));
    expect(panels().map((p) => p.getAttribute("aria-label"))).toEqual([`Details for ${b.name}`]);
    expect(key(b).getAttribute("aria-expanded")).toBe("true");

    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(panels()).toEqual([]);
    expect(document.activeElement).toBe(key(b));
  });

  it("opens from the row's body, and not from another control on the row", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    vi.spyOn(api, "identify").mockResolvedValue({ ok: true } as never);

    fireEvent.click(screen.getByRole("button", { name: `Blink ${d.name}` }));
    expect(panels()).toEqual([]);
    fireEvent.click(screen.getByTestId("device-card").querySelector(".rd-dev-name")!);
    expect(panels()).toHaveLength(1);
  });

  it("says why an absent device cannot be blinked", async () => {
    const d = device({ connected: false });
    await show([d], [lightOf(d)]);

    expect((screen.getByRole("button", { name: `Blink ${d.name}` }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(key(d));
    expect(screen.getByText(/Not answering\. Check it is plugged in; the app looks again every 4 seconds\./)).toBeTruthy();
  });

  it("Blink lights the whole light, and says Blinking until the daemon stops it", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    const identify = vi.spyOn(api, "identify").mockResolvedValue({ ok: true } as never);
    vi.useFakeTimers();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: `Blink ${d.name}` }));
    });
    expect(identify).toHaveBeenCalledWith(d.id, { zone: 0, led: 0, count: l.led_count, stop: false });
    expect(screen.getByText("Blinking")).toBeTruthy();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(4000);
    });
    expect(screen.queryByText("Blinking")).toBeNull();
    vi.useRealTimers();
  });

  it("keeps a failed white-balance write on the row and in Details after it is closed", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    vi.spyOn(api, "putWhiteBalance").mockRejectedValue(new Error("The daemon is away."));
    fireEvent.click(key(d));
    const red = await screen.findByRole("slider", { name: `Red gain for ${d.name}` });
    await act(async () => {
      fireEvent.keyDown(red, { key: "Home" });
    });

    await screen.findByText("Not saved");
    fireEvent.click(key(d));
    expect(screen.getByText("Not saved")).toBeTruthy();
    fireEvent.click(key(d));
    expect(within(panels()[0]!).getByText(/The daemon is away/)).toBeTruthy();
  });
});
