// The finished Devices page (#715): page states, the page's keys, the closing motion and the
// names the status popover uses.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { getSnap, patchSnap } from "@/lib/store";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LightView } from "@/proto/LightView";
import { DevicesView } from "@/views/DevicesView";
import { StatusStrip } from "@/shell/StatusStrip";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, prefetch: () => {} }),
  usePathname: () => "/devices/",
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let narrow = false;
let reduced = false;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: query.includes("max-width") ? narrow : query.includes("reduced-motion") ? reduced : false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
  Element.prototype.scrollBy = (() => {}) as typeof Element.prototype.scrollBy;
  document.documentElement.scrollBy = (() => {}) as typeof Element.prototype.scrollBy;
});

afterEach(() => {
  cleanup();
  narrow = false;
  reduced = false;
  vi.restoreAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null, lights: null, chains: null, status: null });
});

const WHY = "Why isn't my device here?";

function device(id: string, name: string, connected = true): DeviceInfo {
  return {
    id,
    name,
    vendor: "Arctic",
    kind: "other",
    adapter: "openrgb",
    adapter_index: 0,
    serial: id,
    location: "",
    connected,
    zones: [{ index: 0, name: "Strip", kind: { type: "linear" }, led_count: 8, min_leds: 8, max_leds: 8, resizable: false }],
  };
}

function lightOf(d: DeviceInfo, label: string): LightView {
  return {
    light: { id: `light-${d.id}`, device_id: d.id, zone_index: 0, name: label, leds: { start: 0, count: 8 }, first_led: null, reversed: false, arrangement: "linear" },
    led_count: 8,
    label,
  } as unknown as LightView;
}

async function page(devices: DeviceInfo[] | null, devicesError: string | null = null) {
  vi.spyOn(api, "getWhiteBalance").mockResolvedValue({ devices: {} });
  patchSnap({ devices, devicesError, lights: devices?.map((d) => lightOf(d, d.name)) ?? null, chains: [] });
  const drawn = render(
    <StripSlotsProvider>
      <div data-testid="bar">
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
      </div>
      <DevicesView />
    </StripSlotsProvider>,
  );
  await act(async () => {});
  return drawn;
}

const bar = () => screen.getByTestId("bar");

describe("the page's keys", () => {
  it("puts the checklist key in the top bar, once", async () => {
    await page([device("a", "One")]);
    expect(screen.getAllByRole("link", { name: WHY })).toHaveLength(1);
    expect(within(bar()).getByRole("link", { name: WHY })).toBeTruthy();
  });

  it("puts it above the list where the bar is narrow", async () => {
    narrow = true;
    await page([device("a", "One")]);
    expect(within(bar()).queryByRole("link", { name: WHY })).toBeNull();
    const key = screen.getByRole("link", { name: WHY });
    expect(key.compareDocumentPosition(screen.getByTestId("device-card")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

describe("page states", () => {
  it("has one checklist key on an empty page, in its middle, with Try again", async () => {
    await page([]);
    expect(screen.getByRole("heading", { name: "No device found" })).toBeTruthy();
    expect(screen.getAllByRole("link", { name: WHY })).toHaveLength(1);
    expect(within(bar()).queryByRole("link", { name: WHY })).toBeNull();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("has one checklist key on a failed first read", async () => {
    await page(null, "the request came back with an error");
    expect(screen.getByText("The devices could not be read")).toBeTruthy();
    expect(screen.getAllByRole("link", { name: WHY })).toHaveLength(1);
    expect(within(bar()).queryByRole("link", { name: WHY })).toBeNull();
  });

  it("keeps the rows under a stale list and says the last read failed", async () => {
    await page([device("a", "One")], "the request came back with an error");
    expect(screen.getByText("The list may be out of date: the last read failed.")).toBeTruthy();
    expect(screen.getByTestId("device-card")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });
});

describe("closing Details", () => {
  const panels = (root: HTMLElement) => root.querySelectorAll("[data-closing]");
  const details = (name: string) => screen.getByRole("button", { name: `Details for ${name}` });

  it("keeps the panel, inert, until its motion ends", async () => {
    const { container } = await page([device("a", "One")]);
    fireEvent.click(details("One"));
    fireEvent.click(details("One"));
    expect(screen.queryByRole("region", { name: "Details for One" })).toBeNull();
    const [shut] = panels(container);
    expect(shut!.hasAttribute("inert")).toBe(true);
    // jsdom has no AnimationEvent, so React listens for the prefixed name.
    fireEvent(shut!, new Event("webkitAnimationEnd", { bubbles: true }));
    expect(panels(container)).toHaveLength(0);
  });

  it("closes one while another opens", async () => {
    const { container } = await page([device("a", "One"), device("b", "Two")]);
    fireEvent.click(details("One"));
    fireEvent.click(details("Two"));
    expect(screen.getByRole("region", { name: "Details for Two" })).toBeTruthy();
    expect(panels(container)).toHaveLength(1);
  });

  it("is instant with reduced motion", async () => {
    reduced = true;
    const { container } = await page([device("a", "One")]);
    fireEvent.click(details("One"));
    fireEvent.click(details("One"));
    expect(panels(container)).toHaveLength(0);
    expect(container.querySelector('[role="region"][aria-label="Details for One"]')).toBeNull();
  });
});

describe("the status popover", () => {
  it("names an absent light as its Devices row does", async () => {
    const away = device("a", "Lian Li UNI FAN", false);
    patchSnap({ devices: [away], lights: [lightOf(away, "Intake fan")], chains: [], status: { openrgb: "connected", service: "connected", devices_connected: 0, devices_total: 1, faults: [], conflicts: [], active_effects: [], active_scene: null, power: "running", brightness: 100, fps_target: 30, fps_measured: 30, frame_time_ms: 33, onboarding_complete: true } as never });
    render(
      <StripSlotsProvider>
        <StatusStrip detailsOpen onDetailsOpen={() => {}} />
      </StripSlotsProvider>,
    );
    await act(async () => {});

    expect(document.body.textContent).toContain("Intake fan");
  });
});

describe("review round 1 of the last part (#898)", () => {
  const failed = "the request came back with an error";
  const details = (name: string) => screen.getByRole("button", { name: `Details for ${name}` });
  const press = async (el: HTMLElement) => {
    await act(async () => {
      el.focus();
      fireEvent.click(el);
    });
  };

  it("shows Try again working on the stale line, and says when it failed again", async () => {
    let fail!: (e: Error) => void;
    const rescan = vi.spyOn(api, "rescanDevices").mockImplementation(
      () => new Promise((_, reject) => (fail = reject)),
    );
    await page([device("a", "One")], failed);
    const key = screen.getByRole("button", { name: "Try again" });

    await press(key);
    expect(key.getAttribute("aria-busy")).toBe("true");
    expect(document.querySelector('[data-slot="stale-notice"]')!.textContent).toContain("Trying again…");
    await press(key);
    expect(rescan).toHaveBeenCalledTimes(1);

    await act(async () => fail(new Error(failed)));
    expect(key.getAttribute("aria-busy")).toBeNull();
    expect(document.querySelector('[data-slot="stale-notice"]')!.textContent).toContain("Tried again, and it failed.");
  });

  it("keeps the focus on a neighbor when a stale line clears under Try again", async () => {
    await page([device("a", "One")], failed);
    screen.getByRole("button", { name: "Try again" }).focus();
    await act(async () => patchSnap({ devicesError: null }));
    expect(document.activeElement).not.toBe(document.body);
  });

  async function moved(devices: DeviceInfo[], name: string) {
    const drawn = await page(devices);
    await press(details(name));
    await press(screen.getByRole("button", { name: "Move the start on one LED" }));
    return drawn;
  }

  it("keeps the focus on the next key when Undo takes back the last step", async () => {
    vi.spyOn(api.lights, "patch").mockResolvedValue({} as never);
    await moved([device("a", "One")], "One");
    const undo = await screen.findByRole("button", { name: /^Undo LED 1/ });
    await press(undo);
    expect(screen.queryByRole("button", { name: /^Undo / })).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("link", { name: WHY }));
  });

  it("names twin lights apart on the Undo key", async () => {
    vi.spyOn(api.lights, "patch").mockResolvedValue({} as never);
    const twin = (id: string, at: string) => ({ ...device(id, "ENE DRAM"), location: at });
    await moved([twin("a", "0x71"), twin("b", "0x73")], "ENE DRAM 0x73");
    expect(await screen.findByRole("button", { name: "Undo LED 1 on ENE DRAM 0x73" })).toBeTruthy();
  });

  it("puts a step back when its undo fails", async () => {
    const patch = vi.spyOn(api.lights, "patch").mockResolvedValue({} as never);
    // The reread after the move: the light holds what the move wrote.
    const view = lightOf(device("a", "One"), "One");
    vi.spyOn(api.lights, "list").mockResolvedValue({ lights: [{ ...view, light: { ...view.light, first_led: 1 } }] });
    await moved([device("a", "One")], "One");
    patch.mockRejectedValue(new Error("refused"));
    patch.mockClear();
    await press(screen.getByRole("button", { name: /^Undo LED 1/ }));
    expect(patch).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: /^Undo LED 1/ })).toBeTruthy();
  });

  it("shows white off on a panel reopened within its closing motion", async () => {
    const flash = vi.spyOn(api.lights, "flash").mockResolvedValue({ ok: true });
    await page([device("a", "One")]);
    await press(details("One"));
    await press(screen.getByRole("button", { name: "Show white on all lights" }));
    await press(details("One"));
    await press(details("One"));
    const key = screen.getByRole("button", { name: "Show white on all lights" });
    expect(key.getAttribute("aria-pressed")).toBe("false");
    expect(flash).toHaveBeenLastCalledWith(expect.objectContaining({ stop: true }));
  });

  /** A rescan that answers when the test says, so no read is left pending for the next one. */
  function heldRescan() {
    let done!: () => void;
    vi.spyOn(api, "rescanDevices").mockImplementation(() => new Promise((ok) => (done = () => ok({ devices: [] }))));
    return () => act(async () => done());
  }

  it("draws a placeholder while a retry runs on a machine with no devices", async () => {
    const answer = heldRescan();
    patchSnap({ status: { openrgb: "connected", devices_connected: 0, devices_total: 0, faults: [] } as never });
    const { container } = await page([]);
    await press(screen.getByRole("button", { name: "Try again" }));
    expect(container.querySelectorAll('[data-testid="device-card"]').length).toBeGreaterThan(0);
    await answer();
  });

  it("holds the retry's frame where it was on a narrow empty page", async () => {
    narrow = true;
    const answer = heldRescan();
    await page([]);
    await press(screen.getByRole("button", { name: "Try again" }));
    expect(screen.queryByRole("link", { name: WHY })).toBeNull();
    await answer();
  });
});

describe("a panel opened in a narrow window", () => {
  it("is scrolled so the pressed row stays under the top bar", async () => {
    reduced = true;
    const bar = document.body.appendChild(document.createElement("div"));
    bar.className = "strip-inner";
    const box = (top: number, height: number) => ({ top, bottom: top + height, height }) as DOMRect;
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      if (this === bar) return box(0, 47);
      if (this.matches("[data-row]")) return box(400, 120);
      if (this.matches('[role="region"]')) return box(520, 900);
      return box(0, 0);
    });
    const scrollBy = vi.spyOn(document.documentElement, "scrollBy");
    await page([device("a", "One")]);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Details for One" }));
    });
    expect(scrollBy).toHaveBeenLastCalledWith({ top: 353, behavior: "auto" });
    bar.remove();
  });
});
