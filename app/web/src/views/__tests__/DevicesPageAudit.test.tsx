// The Devices page after the audit-fixes batch. Each case is one finding, checked on what the
// person sees or what the page sends, not on which branch ran: the row's detail line, a dropped
// device's words, the one direction control, the order controls a one-LED light does not get, a
// key that paints its press before the answer, a rename that ends when the focus leaves, the
// help link's target, and the white balance panel's live writes, its white-lights key and its
// Close.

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

/** Opens one device's white balance panel under its row. */
/** A light's controls are in its row's Details (#715). */
const openDetails = () => fireEvent.click(screen.getByRole("button", { name: /^Details for / }));

async function openWhiteBalance(d: DeviceInfo): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: `Details for ${d.name}` }));
  return screen.findByRole("group", { name: `White balance channels for ${d.name}` });
}

describe("a Devices row", () => {
  it("the page header says 1 LED for a one-LED setup, not 1 LEDs", async () => {
    // The header context portals into the strip slot, so the page is drawn inside its provider.
    const devices = [device({ zones: [zone(0, "Strip", { type: "linear" }, 1)] })];
    patchSnap({
      devices,
      devicesTotal: devices.length,
      devicesError: null,
      lights: [],
      chains: [],
      status: null,
      statusError: null,
    });
    render(
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <DevicesView />
      </StripSlotsProvider>,
    );
    await screen.findAllByTestId("device-card");
    await waitFor(() =>
      expect(document.querySelector(".rd-context")?.textContent).toContain("connected · 1 LED"),
    );
    expect(document.querySelector(".rd-context")?.textContent).toContain("1/1");
    expect(document.body.textContent).not.toMatch(/\b1 LEDs\b/);
  });

  it("names the kind and the vendor, and keeps the adapter's id out of the detail line", async () => {
    // Two sticks of one model: the address tells them apart, in the second line and the
    // accessible name (#715), with no adapter index beside it.
    const first = device({ id: "openrgb:i2c-1", name: "ENE DRAM", vendor: "ENE", kind: "dram", location: "I2C: address 0x75" });
    const second = device({ id: "openrgb:i2c-2", name: "ENE DRAM", vendor: "ENE", kind: "dram", location: "I2C: address 0x73" });
    await show([first, second]);

    const card = screen.getAllByTestId("device-card")[0] as HTMLElement;
    const sub = card.querySelector(".rd-dev-sub") as HTMLElement;
    expect(sub.textContent).toMatch(/^Memory · ENE · 0x7[35]$/);
    expect(sub.textContent).not.toContain("openrgb");
    expect(sub.textContent).not.toContain("#9");
    expect(card.querySelector(".rd-dev-name")?.textContent).toBe("ENE DRAM");
    expect(card.getAttribute("aria-label")).toMatch(/^ENE DRAM 0x7[35]$/);
  });

  it("says what to check when a device drops off, and marks its return once", async () => {
    const away = device({ connected: false });
    await show([away]);

    // One status, and the advice is the row's second line.
    const advice = screen.getByText("Check it is plugged in");
    expect(advice.classList.contains("rd-dev-sub")).toBe(true);
    const row = advice.closest(".rd-dev-row") as HTMLElement;
    /** The line the row shows now: the other state's copy is there unseen, to hold the height. */
    const line = () => row.querySelector(".rd-dev-sub")!.textContent;
    expect([...row.querySelectorAll(".state")].map((el) => el.textContent)).toEqual(["Not answering"]);

    await act(async () => {
      patchSnap({ devices: [{ ...away, connected: true }] });
    });
    await screen.findByText("Back just now");
    expect([...row.querySelectorAll(".state")].map((el) => el.textContent)).toEqual(["Back just now"]);
    expect(line()).not.toContain("Check it is plugged in");
  });

  it("gives a light one direction control, not a second one inside the LED diagram", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    openDetails();

    const card = screen.getByTestId("device-card");
    expect(within(card).getByRole("switch", { name: "Runs the other way" })).toBeTruthy();
    expect(within(card).queryByTestId("led-order-direction")).toBeNull();
  });

  it("gives a one-LED light no LED-order slider and no direction switch", async () => {
    const mic = device({
      id: "openrgb:mic-1",
      name: "HyperX Quadcast S",
      vendor: "HyperX",
      kind: "microphone",
      zones: [zone(0, "Microphone", { type: "single" }, 2)],
    });
    await show([mic], [lightOf(mic)]);
    openDetails();

    const card = screen.getByTestId("device-card");
    expect(within(card).queryByTestId("light-led-order")).toBeNull();
    expect(within(card).queryByRole("switch", { name: "Runs the other way" })).toBeNull();
  });

  it("paints a pressed switch at once, and puts it back when the write fails", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    openDetails();
    let fail!: (e: Error) => void;
    const patch = vi
      .spyOn(api.lights, "patch")
      .mockImplementation(() => new Promise<LightView>((_resolve, reject) => (fail = reject)));

    const sw = within(screen.getByTestId("device-card")).getByRole("switch", { name: "Runs the other way" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    await act(async () => {
      fireEvent.click(sw);
    });
    // The press is the position now, before the daemon has answered.
    expect(patch).toHaveBeenCalledWith(l.light.id, expect.objectContaining({ reversed: true }));
    expect(sw.getAttribute("aria-checked")).toBe("true");

    await act(async () => {
      fail(new Error("The daemon is away."));
    });
    expect(sw.getAttribute("aria-checked")).toBe("false");
  });

  it("finishes a rename when the focus leaves the field", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    // As the daemon answers: the patch returns the renamed light, and the next read has it.
    const renamed: LightView = { ...l, light: { ...l.light, name: "Intake fan" } };
    let land!: () => void;
    let read!: () => void;
    const patch = vi
      .spyOn(api.lights, "patch")
      .mockImplementation(() => new Promise((resolve) => (land = () => resolve(renamed))));
    const list = vi
      .spyOn(api.lights, "list")
      .mockImplementation(() => new Promise((resolve) => (read = () => resolve({ lights: [renamed] }))));

    openDetails();
    const field = screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement;
    const shown: string[] = [];
    const watch = () => shown.push(field.value);
    fireEvent.change(field, { target: { value: "Intake fan" } });
    await act(async () => {
      fireEvent.blur(field);
    });
    watch();
    expect(patch).toHaveBeenCalledWith(l.light.id, { name: "Intake fan" });

    await act(async () => land());
    watch();
    expect(list).toHaveBeenCalled();
    await act(async () => read());
    watch();

    // Never the old name: not while the write is out, not before or after the list is back.
    expect(shown).toEqual(["Intake fan", "Intake fan", "Intake fan"]);
  });

  it("puts the old name back when the write fails", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    openDetails();
    vi.spyOn(api.lights, "patch").mockRejectedValue(new Error("The daemon is away."));
    const field = screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement;
    const before = field.value;
    fireEvent.change(field, { target: { value: "Intake fan" } });
    await act(async () => {
      fireEvent.blur(field);
    });
    expect(field.value).toBe(before);
  });

  it("Escape cancels a typed name, writes nothing and leaves Details open", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    openDetails();
    const patch = vi.spyOn(api.lights, "patch");
    const field = screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement;
    const before = field.value;
    fireEvent.change(field, { target: { value: "Intake fan" } });
    await act(async () => {
      fireEvent.keyDown(field, { key: "Escape" });
      fireEvent.blur(field);
    });
    expect(field.value).toBe(before);
    expect(patch).not.toHaveBeenCalled();
    expect(screen.getByRole("region", { name: /^Details for / })).toBeTruthy();
  });

  it("opens the checklist itself from the empty state, not the help home", async () => {
    patchSnap({ devices: [], devicesTotal: 0, devicesError: null, lights: [], chains: [], status: null, statusError: null });
    render(<DevicesView />);

    const link = await screen.findByRole("link", { name: "Why isn't my device here?" });
    expect(link.getAttribute("href")).toMatch(/^\/help\/?#checklist$/);
  });
});

describe("the white balance panel", () => {
  it("says a track saves at once, and the Details key only closes", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    const panel = await openWhiteBalance(d);

    expect(within(panel).getByText(/Saved as you move/)).toBeTruthy();
    expect(within(panel).queryByRole("button", { name: "Done" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: `Details for ${d.name}` }));
    expect(screen.queryByRole("group", { name: `White balance channels for ${d.name}` })).toBeNull();
  });

  it("puts white on the lights on request, and takes it off when the panel closes", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    const flash = vi.spyOn(api.lights, "flash").mockResolvedValue({ ok: true });
    const panel = await openWhiteBalance(d);

    const key = within(panel).getByRole("button", { name: "Show white on all lights" });
    await act(async () => {
      fireEvent.click(key);
    });
    expect(flash).toHaveBeenCalledWith({ lights: [l.light.id], stop: false });
    expect(key.getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(screen.getByRole("button", { name: `Details for ${d.name}` }));
    expect(flash).toHaveBeenCalledWith({ lights: [l.light.id], stop: true });
  });

  it("writes a dragged track while it is dragged, and nothing after the release", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    const put = vi
      .spyOn(api, "putWhiteBalance")
      .mockImplementation(async (id, wb) => ({ devices: { [id]: wb } }));
    await openWhiteBalance(d);
    vi.useFakeTimers();

    const red = screen.getByRole("slider", { name: `Red gain for ${d.name}` });
    await act(async () => {
      fireEvent.pointerDown(red, { pointerId: 1, clientX: 40 });
    });
    // The drag has moved the track, but the throttle's window has not passed yet.
    expect(put).not.toHaveBeenCalled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60);
    });
    expect(put).toHaveBeenCalledTimes(1);
    expect(put).toHaveBeenLastCalledWith(d.id, { red: 0, green: 1, blue: 1 });

    await act(async () => {
      fireEvent.pointerUp(red, { pointerId: 1, clientX: 40 });
    });
    expect(put).toHaveBeenCalledTimes(2);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60);
    });
    // The release was the last word: the throttled copy that was waiting never went out.
    expect(put).toHaveBeenCalledTimes(2);
  });

  it("renews white on the lights past the daemon's watchdog, and stops it on close", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    const flash = vi.spyOn(api.lights, "flash").mockResolvedValue({ ok: true });
    const panel = await openWhiteBalance(d);
    vi.useFakeTimers();

    fireEvent.click(within(panel).getByRole("button", { name: "Show white on all lights" }));
    expect(flash).toHaveBeenCalledTimes(1);
    expect(flash).toHaveBeenLastCalledWith({ lights: [l.light.id], stop: false });

    // The identify override stops itself after 4 s: past that the flash must have been renewed.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4100);
    });
    expect(flash.mock.calls.filter(([body]) => body.stop === false).length).toBeGreaterThanOrEqual(3);

    const sent = flash.mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: `Details for ${d.name}` }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(flash).toHaveBeenLastCalledWith({ lights: [l.light.id], stop: true });
    // Nothing is renewed once the panel is gone.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4100);
    });
    expect(flash).toHaveBeenCalledTimes(sent + 1);
  });

  it("sends the stop after a renew that is still on its way, so white cannot come back", async () => {
    const d = device();
    const l = lightOf(d);
    await show([d], [l]);
    let settleRenew!: () => void;
    const flash = vi.spyOn(api.lights, "flash").mockResolvedValue({ ok: true });
    const panel = await openWhiteBalance(d);
    vi.useFakeTimers();
    fireEvent.click(within(panel).getByRole("button", { name: "Show white on all lights" }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    // The next renew hangs on its way to the daemon.
    flash.mockImplementationOnce(() => new Promise((resolve) => (settleRenew = () => resolve({ ok: true }))));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    const renewAt = flash.mock.calls.length;
    expect(flash).toHaveBeenLastCalledWith({ lights: [l.light.id], stop: false });
    fireEvent.click(screen.getByRole("button", { name: `Details for ${d.name}` }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    // The stop waits for the renew: sent before it, the renew would turn white back on.
    expect(flash).toHaveBeenCalledTimes(renewAt);
    await act(async () => {
      settleRenew();
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(flash).toHaveBeenCalledTimes(renewAt + 1);
    expect(flash).toHaveBeenLastCalledWith({ lights: [l.light.id], stop: true });
  });

  it("sends the release write after the live write that is still on its way", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    let settleLive!: (v: WhiteBalances) => void;
    const put = vi
      .spyOn(api, "putWhiteBalance")
      .mockImplementationOnce(
        () =>
          new Promise<WhiteBalances>((resolve) => {
            settleLive = resolve;
          }),
      )
      .mockImplementation(async (id, wb) => ({ devices: { [id]: wb } }));
    await openWhiteBalance(d);
    vi.useFakeTimers();

    const red = screen.getByRole("slider", { name: `Red gain for ${d.name}` });
    await act(async () => {
      fireEvent.pointerDown(red, { pointerId: 1, clientX: 40 });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60);
    });
    expect(put).toHaveBeenCalledTimes(1);

    await act(async () => {
      fireEvent.pointerUp(red, { pointerId: 1, clientX: 40 });
    });
    // The live write is still out: the release waits, or the device would keep the live value.
    expect(put).toHaveBeenCalledTimes(1);

    await act(async () => {
      settleLive({ devices: {} });
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(put).toHaveBeenCalledTimes(2);
    expect(put).toHaveBeenLastCalledWith(d.id, { red: 0, green: 1, blue: 1 });
  });

  it("drops a pending live write when the panel closes", async () => {
    const d = device();
    await show([d], [lightOf(d)]);
    const put = vi
      .spyOn(api, "putWhiteBalance")
      .mockImplementation(async (id, wb) => ({ devices: { [id]: wb } }));
    const panel = await openWhiteBalance(d);
    vi.useFakeTimers();

    const red = screen.getByRole("slider", { name: `Red gain for ${d.name}` });
    await act(async () => {
      fireEvent.pointerDown(red, { pointerId: 1, clientX: 40 });
    });
    expect(put).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: `Details for ${d.name}` }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60);
    });
    // The drag's live value belonged to a panel that is gone: it is never written.
    expect(put).not.toHaveBeenCalled();
  });
});

describe("the Devices rows (#715)", () => {
  const hub = (id: string, name: string) => {
    const d = device({ id, name: "Lian Li UNI FAN", vendor: "Lian Li", kind: "other" });
    return { ...d, zones: [{ ...d.zones[0]!, name }] };
  };

  it("lists hubs that share a name by zone, and keeps each row's place when one reconnects", async () => {
    await show([hub("a", "Front fan"), { ...hub("b", "Floor fan"), connected: false }]);
    const titles = () => screen.getAllByTestId("device-card").map((c) => c.querySelector(".rd-dev-name")?.textContent);
    expect(titles()).toEqual(["Floor fan", "Front fan"]);
    await act(async () => {
      patchSnap({ devices: [{ ...hub("a", "Front fan"), connected: false }, hub("b", "Floor fan")] });
    });
    expect(titles()).toEqual(["Floor fan", "Front fan"]);
  });
});

describe("a failed edit (#715)", () => {
  it("shows Not saved as the row's status, until an edit lands", async () => {
    const d = device({});
    const l = lightOf(d);
    vi.spyOn(api.lights, "patch").mockRejectedValueOnce(new Error("refused")).mockResolvedValue(l);
    await show([d], [l]);
    openDetails();
    const card = screen.getByTestId("device-card");
    const status = () => [...card.querySelectorAll(".state")].map((el) => el.textContent);
    const toggle = within(card).getByRole("switch", { name: "Runs the other way" });
    fireEvent.click(toggle);
    await waitFor(() => expect(status()).toEqual(["Not saved"]));
    await waitFor(() => expect((toggle as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => expect(status()).toEqual(["Connected"]));
  });
});
