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
import { Fan, Keyboard } from "@phosphor-icons/react";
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

describe("a panel that opens below the list's foot (#715)", () => {
  /** jsdom lays nothing out: the list is 0 to 600, the row and its panel sit where the case puts them. */
  async function open(rowTop: number, panelHeight: number, motion: "full" | "reduced" = "full") {
    if (motion === "reduced") document.documentElement.setAttribute("data-motion", "reduced");
    const box = (top: number, height: number) => ({ top, bottom: top + height, height }) as DOMRect;
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      if (this.matches("[data-row]")) return box(rowTop, 52);
      if (this.matches('[role="region"]')) return box(rowTop + 52, panelHeight);
      if (this.matches(".rd-dev-list")) return box(0, 600);
      return box(0, 0);
    });
    const d = device();
    await show([d], [lightOf(d)]);
    const list = document.querySelector<HTMLElement>(".rd-dev-list")!;
    list.style.overflowY = "auto";
    Object.defineProperty(list, "scrollHeight", { value: 2000 });
    Object.defineProperty(list, "clientHeight", { value: 600 });
    const scrollBy = vi.fn();
    list.scrollBy = scrollBy;
    key(d).focus();
    fireEvent.click(key(d));
    const grown = () => fireEvent.animationEnd(panels()[0]!);
    return { d, scrollBy, grown };
  }
  afterEach(() => document.documentElement.removeAttribute("data-motion"));

  it("scrolls just enough, once the panel has grown, and leaves the focus on the key", async () => {
    const { d, scrollBy, grown } = await open(500, 200);
    grown();
    expect(scrollBy.mock.calls).toEqual([[{ top: 152, behavior: "smooth" }]]);
    expect(document.activeElement).toBe(key(d));
  });

  it("stops with the pressed row at the top when the panel is taller than the list", async () => {
    const { scrollBy, grown } = await open(500, 900);
    grown();
    expect(scrollBy.mock.calls).toEqual([[{ top: 500, behavior: "smooth" }]]);
  });

  it("does not scroll when the panel already fits", async () => {
    const { scrollBy, grown } = await open(100, 200);
    grown();
    expect(scrollBy).not.toHaveBeenCalled();
  });

  it("scrolls at once with reduced motion", async () => {
    const { scrollBy } = await open(500, 200, "reduced");
    expect(scrollBy.mock.calls).toEqual([[{ top: 152, behavior: "auto" }]]);
  });
});

describe("Blink where identify cannot light, and beside white (#715)", () => {
  const blinkKey = (d: DeviceInfo) => screen.getByRole("button", { name: `Blink ${d.name}` }) as HTMLButtonElement;

  // #1089: the rings of a pad with no saved profile stay dark; the row that lists them says why.
  it("says on a stick ring that the controller has no saved profile (#1089)", async () => {
    const why =
      "This controller has no saved profile for the mode it is in (XInput), so there are no settings to show and its ring lights cannot be set.";
    const read = vi.spyOn(api, "peripheral").mockResolvedValue({ problem: why } as never);
    const d = device({ id: "ring:8bitdo-ultimate-2", name: "8BitDo rings" });
    await show([d], [lightOf(d, { arrangement: "ring" })]);
    fireEvent.click(screen.getAllByRole("button", { name: /^Details for 8BitDo rings/ })[0]!);
    expect(await screen.findByText(why)).toBeTruthy();
    // A plain read of what the service already knows: the pad is not asked.
    expect(read.mock.calls).toEqual([["eightbitdo-ultimate-2:2dc8"]]);
  });

  // #1205: no ring color is saved to a pad in DInput mode either.
  it("says on a stick ring that the controller is in DirectInput mode (#1205)", async () => {
    const why = "This controller is in DirectInput mode. canvas-rgb cannot save to it safely yet.";
    vi.spyOn(api, "peripheral").mockResolvedValue({ problem: why } as never);
    const d = device({ id: "ring:8bitdo-ultimate-2", name: "8BitDo rings" });
    await show([d], [lightOf(d, { arrangement: "ring" })]);
    fireEvent.click(screen.getAllByRole("button", { name: /^Details for 8BitDo rings/ })[0]!);
    expect(await screen.findByText(why)).toBeTruthy();
  });

  it("is off on a stick ring, says why in Details, and Blink LED 1 is off too", async () => {
    const d = device({ id: "ring:pad", name: "Left stick" });
    await show([d], [lightOf(d, { arrangement: "ring" })]);
    const identify = vi.spyOn(api, "identify");

    expect(blinkKey(d).disabled).toBe(true);
    fireEvent.click(key(d));
    expect(screen.getByText(/does not flash the controller's stick rings/)).toBeTruthy();
    expect((screen.getByTestId("led-order-identify") as HTMLButtonElement).disabled).toBe(true);
    expect(identify).not.toHaveBeenCalled();
  });

  it("only the newest Blink's failure clears Blinking, and says why on the row", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    let fail!: (e: Error) => void;
    vi.spyOn(api, "identify")
      .mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)))
      .mockResolvedValueOnce({ ok: true } as never)
      .mockRejectedValueOnce(new Error("a header is being set up"));

    fireEvent.click(blinkKey(d));
    fireEvent.click(blinkKey(d));
    await act(async () => fail(new Error("too late")));
    expect(screen.getByText("Blinking")).toBeTruthy();

    await act(async () => {
      fireEvent.click(blinkKey(d));
    });
    expect(screen.queryByText("Blinking")).toBeNull();
    expect(screen.getByText(/a header is being set up/)).toBeTruthy();
  });

  it("the newest press wins between Blink and white on all lights", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    vi.spyOn(api, "identify").mockResolvedValue({ ok: true } as never);
    const flash = vi.spyOn(api.lights, "flash").mockResolvedValue({ ok: true });
    fireEvent.click(key(d));
    const white = screen.getByRole("button", { name: "Show white on all lights" });

    await act(async () => {
      fireEvent.click(white);
    });
    await act(async () => {
      fireEvent.click(blinkKey(d));
    });
    expect(white.getAttribute("aria-pressed")).toBe("false");
    // White sends no stop: that would end the Blink that replaced it.
    expect(flash.mock.calls.map(([body]) => body.stop)).toEqual([false]);
    expect(screen.getByText("Blinking")).toBeTruthy();

    await act(async () => {
      fireEvent.click(white);
    });
    expect(screen.queryByText("Blinking")).toBeNull();
    expect(white.getAttribute("aria-pressed")).toBe("true");
  });
});

// #936 A-303: a whole device keeps its own icon whatever layout it is set to. The fan mark is
// for the parts of a header, laid out as a ring; a keyboard set to Ring is still a keyboard.
describe("a ring keyboard's mark (#936 A-303)", () => {
  const pathsOf = (root: ParentNode) =>
    [...root.querySelectorAll("path")].map((p) => p.getAttribute("d")).join("|");

  it("shows the keyboard icon, not the fan, beside the word Keyboard", async () => {
    const d = device({ id: "openrgb:kb", name: "Fake Keyboard", kind: "keyboard" });
    await show([d], [lightOf(d, { arrangement: "ring" })]);

    const row = screen.getByText("Fake Keyboard").closest("[data-row]")!;
    const glyph = row.querySelector("svg")!;
    const icons = render(
      <span data-testid="icons">
        <Keyboard />
        <Fan />
      </span>,
    );
    const [keyboardSvg, fanSvg] = [...icons.getByTestId("icons").querySelectorAll("svg")];
    expect(pathsOf(glyph)).toBe(pathsOf(keyboardSvg!));
    expect(pathsOf(glyph)).not.toBe(pathsOf(fanSvg!));
  });
});
