import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "@/lib/errors";
import { requestNavigation } from "@/lib/navigationGuard";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import { DisplaysView } from "@/views/DisplaysView";
import { PeripheralsView } from "@/views/PeripheralsView";

// Flow F8 of #473: Displays and Peripherals hold edits until Save, and leaving them dropped the
// edits without asking. `requestNavigation` is what a rail link and the palette call.

const world = vi.hoisted(() => ({ state: {} as Record<string, unknown> }));
const { api } = vi.hoisted(() => ({
  api: {
    putDisplay: vi.fn(),
    peripherals: vi.fn(),
    peripheral: vi.fn(),
    patchPeripheral: vi.fn(),
    peripheralRead: vi.fn(),
  },
}));

vi.mock("@/lib/store", () => ({
  useSnap: (sel: (s: Record<string, unknown>) => unknown) => sel(world.state),
  refreshDisplays: vi.fn(async () => {}),
  retryDisplays: vi.fn(),
  SLOW_POLL_MS: 30_000,
}));
vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {} }),
  usePathname: () => "/displays/",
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
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(async () => {
  cleanup();
  // A guard entry taken back on the way out moves the history a tick later.
  await new Promise((r) => setTimeout(r, 20));
});

const row: DisplayStatus = {
  info: {
    id: "disp:one",
    name: "Pump head",
    digits: 4,
    max_decimals: 1,
    modes: ["temperature"],
    connected: true,
    blocked_by: null,
  },
  config: { device: "disp:one", source: { kind: "cpu_temp" }, unit: "celsius", decimals: 0, blink_above: null },
  shown: { value: 50, decimals: 0, unit: "celsius", mode: "temperature", blink: false },
};

const mouse = {
  id: "x6:one",
  name: "Test Mouse",
  vendor: "Attack Shark",
  kind: "mouse" as const,
  adapter: "attack-shark-x6",
  serial: "",
  location: "",
  connected: true,
};

const held: PeripheralDetail = {
  info: mouse,
  schema: {
    device: mouse.id,
    kind: "mouse",
    sections: [
      {
        id: "s",
        title: "Sensor",
        properties: [
          { key: "rate", label: "Polling rate", kind: { type: "choice", options: ["500", "1000"], default: "500" } },
        ],
      },
    ],
    read_only: [],
    unreported: [],
  } as unknown as PeripheralDetail["schema"],
  values: { rate: { type: "choice", value: "500" } },
  access: { reads: true, writes: true },
  problem: null,
};

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  world.state = {
    displays: [row],
    displaysError: null,
    displaysUnsupported: false,
    fans: null,
    fansError: null,
    pending: [],
  };
  api.peripherals.mockResolvedValue({ peripherals: [mouse] });
  api.peripheral.mockResolvedValue(held);
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
});

const pages = [
  {
    name: "Displays",
    view: <DisplaysView />,
    saved: "°C",
    edited: "°F",
    control: (label: string) => screen.findByRole("radio", { name: label }),
    write: () => api.putDisplay,
  },
  {
    name: "Peripherals",
    view: <PeripheralsView />,
    saved: "500",
    edited: "1000",
    control: (label: string) => screen.findByRole("radio", { name: label }),
    write: () => api.patchPeripheral,
  },
];

const prompt = () => screen.queryByRole("alertdialog", { name: "Unsaved changes" });
const key = (name: string) => within(prompt()!).getByRole("button", { name: new RegExp(`^${name}`) });
const warns = () => {
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
};

describe.each(pages)("$name with an edit that is not saved", ({ view, saved, edited, control, write }) => {
  const checked = async (label: string) => (await control(label)).getAttribute("aria-checked");
  const open = async (label: string) => {
    const target = await control(label);
    await act(async () => {
      fireEvent.click(target);
    });
  };
  const leave = () => {
    const go = vi.fn();
    act(() => {
      requestNavigation(go);
    });
    return go;
  };

  it("asks, and Stay keeps the edit", async () => {
    render(view);
    await open(edited);
    expect(warns()).toBe(true);
    const go = leave();
    expect(prompt()).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(key("Keep editing")));
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(prompt()).toBeNull();
    expect(go).not.toHaveBeenCalled();
    expect(await checked(edited)).toBe("true");
  });

  it("saves, then leaves", async () => {
    write().mockResolvedValue({});
    render(view);
    await open(edited);
    const go = leave();
    fireEvent.click(key("Save"));
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(write()).toHaveBeenCalledTimes(1);
    expect(JSON.stringify(write().mock.calls[0])).toContain(edited === "°F" ? "fahrenheit" : edited);
  });

  it("stays with the edit and the error when the save fails", async () => {
    write().mockRejectedValue(new ApiFailure(422, "invalid", "the device did not take it"));
    render(view);
    await open(edited);
    const go = leave();
    fireEvent.click(key("Save"));
    await screen.findAllByText(/the device did not take it/);
    expect(go).not.toHaveBeenCalled();
    expect(await checked(edited)).toBe("true");
    // The guard is still up for the next try.
    leave();
    expect(prompt()).toBeTruthy();
  });

  it("drops the edit only on Discard", async () => {
    render(view);
    await open(edited);
    const go = leave();
    fireEvent.click(key("Discard"));
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(await checked(saved)).toBe("true");
    expect(write()).not.toHaveBeenCalled();
  });

  it("asks on the browser's Back", async () => {
    render(view);
    await open(edited);
    act(() => window.history.back());
    await waitFor(() => expect(prompt()).toBeTruthy());
    fireEvent.click(key("Keep editing"));
    expect(await checked(edited)).toBe("true");
  });

  it("does not ask when the edit was set back to what is saved", async () => {
    render(view);
    await open(edited);
    await open(saved);
    expect(warns()).toBe(false);
    expect(leave()).toHaveBeenCalledTimes(1);
    expect(prompt()).toBeNull();
  });
});
