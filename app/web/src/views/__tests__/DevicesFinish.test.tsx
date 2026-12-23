// The finished Devices page (#715): page states, the page's keys, the closing motion and the
// names the status popover uses.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { patchSnap } from "@/lib/store";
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
