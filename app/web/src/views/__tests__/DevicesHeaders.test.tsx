// A resizable header and the devices on it, as rows of the Devices list: what state it is in, the
// keys that start and redo its setup, and every device's own controls in its Details.
//
// The routes are the mocked lights and chain routes, so what is checked is the row against them:
// what it says of a header in each state, that the flow opens for that header only, that a part's
// name, kind and direction go to the lights route without a session, and that a part a re-setup
// adds reaches Scenes' own new-light notice.

import { act, cleanup, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const { api } = vi.hoisted(() => ({
  api: {
    chains: {
      list: vi.fn(),
      start: vi.fn(),
      light: vi.fn(),
      cancel: vi.fn(),
      empty: vi.fn(),
      commit: vi.fn(),
    },
    lights: { list: vi.fn(), patch: vi.fn() },
    identify: vi.fn(),
    getWhiteBalance: vi.fn(),
    unknownDevices: vi.fn(async () => ({ devices: [], other: [] })),
    drivers: vi.fn(async () => ({ drivers: [] })),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

const { nav } = vi.hoisted(() => ({ nav: { path: "/devices/" } }));
vi.mock("next/navigation", () => ({
  usePathname: () => nav.path,
  useRouter: () => ({ push: () => {}, replace: () => {}, prefetch: () => {} }),
}));
vi.mock("next/link", () => ({
  default: ({ href, children }: { href: string; children?: React.ReactNode }) => <a href={href}>{children}</a>,
}));

const { sceneRef } = vi.hoisted(() => ({ sceneRef: { current: null as unknown } }));
vi.mock("@/views/scenes/useScene", () => ({ useScene: () => sceneRef.current }));
vi.mock("@/views/scenes/useLightFeed", () => ({ useLightFeed: () => () => null }));

import { getSnap, patchSnap } from "@/lib/store";
import type { ChainPartKind } from "@/proto/ChainPartKind";
import type { ChainSetupState } from "@/proto/ChainSetupState";
import type { ChainView } from "@/proto/ChainView";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LightView } from "@/proto/LightView";
import type { Scene } from "@/proto/Scene";
import type { ZoneInfo } from "@/proto/ZoneInfo";
import { SEEN_LIGHTS_KEY } from "@/views/scenes/newLights";
import { ScenesView } from "@/views/scenes/ScenesView";
import { chainKey, offeredChains } from "@/views/chain/offered";
import { DevicesView } from "@/views/DevicesView";
import { useTakeover } from "@/views/editor/takeover";
import { chainLaterThisLaunch } from "@/views/editor/flow";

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
});

const DEVICE = "openrgb:A1B2C3D4E5F6";
const SESSION = "session-1";
const SETUP = { name: "Light setup" };

function zone(index: number, name: string, leds: number, resizable: boolean): ZoneInfo {
  return {
    index,
    name,
    kind: { type: "linear" },
    led_count: leds,
    min_leds: 0,
    max_leds: 300,
    resizable,
  };
}

/** The board the demo and the fakes both answer with: three resizable headers beside the JAF. */
const BOARD: DeviceInfo = {
  id: DEVICE,
  name: "MSI MYSTIC LIGHT",
  vendor: "MSI",
  kind: "motherboard",
  adapter: "openrgb",
  adapter_index: 3,
  serial: "A1B2C3D4E5F6",
  location: "",
  connected: true,
  zones: [zone(0, "JAF", 0, true), zone(1, "JARGB 1", 120, true), zone(2, "JARGB 2", 96, true)],
};

/** One part of a set-up chain, by position (1-based), at `start` along its zone. */
function part(
  z: number,
  position: number,
  name: string,
  leds: number,
  start: number,
  kind: ChainPartKind,
): LightView {
  return {
    light: {
      id: `${DEVICE}#z${z}p${position}`,
      device_id: DEVICE,
      zone_index: z,
      leds: { start, count: leds },
      name,
      arrangement: kind === "fan" ? "ring" : "strip",
      reversed: false,
      kind,
    },
    led_count: leds,
    connected: true,
    label: name,
  };
}

function chain(z: number, name: string, state: ChainSetupState, parts: LightView[] = [], leds = 120): ChainView {
  return {
    device_id: DEVICE,
    device_name: "MSI MYSTIC LIGHT",
    zone_index: z,
    zone_name: name,
    state,
    leds,
    min_leds: 0,
    max_leds: 300,
    parts,
  };
}

const FAN_ONE = part(2, 1, "Fan 1", 14, 0, "fan");
const FAN_TWO = part(2, 2, "Fan 2", 82, 14, "strip");

function rowOf(zoneName: string): HTMLElement {
  const row = screen
    .getAllByTestId("chain-row")
    .find((el) => el.getAttribute("aria-label") === `MSI MYSTIC LIGHT ${zoneName}`);
  if (!row) throw new Error(`no chain row for ${zoneName}`);
  return row;
}

/** Opens the Details of a header's or a device's row (#715). */
const openDetails = (name: string) => fireEvent.click(screen.getByRole("button", { name: `Details for ${name}` }));

/** A device on a header, with its Details open. */
function openPart(name: string): HTMLElement {
  openDetails(name);
  const el = screen.getByRole("button", { name: `Details for ${name}` }).closest("li");
  if (!el) throw new Error(`no device row for ${name}`);
  return el;
}

/** Lets pending answers land and moves the clock by `ms`. */
async function flush(ms = 0): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

/** Mounts the Devices page with the board and the chains the daemon lists. */
async function showDevices(chains: ChainView[]): Promise<void> {
  api.chains.list.mockResolvedValue({ chains });
  patchSnap({
    devices: [BOARD],
    devicesTotal: 1,
    devicesError: null,
    lights: [],
    lightsError: null,
    chains,
    chainsError: null,
    status: null,
    statusError: null,
  });
  render(<DevicesView />);
  await flush();
  expect(screen.getAllByTestId("device-card").length).toBe(1);
}

describe("a header's row on Devices", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    for (const fn of Object.values(api.chains)) fn.mockReset();
    for (const fn of Object.values(api.lights)) fn.mockReset();
    api.getWhiteBalance.mockReset();
    api.identify.mockReset();
    api.identify.mockResolvedValue({ ok: true });
    api.chains.start.mockResolvedValue({ session: SESSION, restore_to: 120, raised_to: 300 });
    api.chains.light.mockResolvedValue({ ok: true });
    api.chains.cancel.mockResolvedValue({ ok: true });
    api.chains.empty.mockResolvedValue({ ok: true });
    api.chains.commit.mockResolvedValue({ lights: [], final_leds: 120 });
    api.chains.list.mockResolvedValue({ chains: [] });
    api.lights.list.mockResolvedValue({ lights: [] });
    api.lights.patch.mockImplementation(async (id: string, body: Record<string, unknown>) => ({
      light: {
        id,
        device_id: DEVICE,
        zone_index: 2,
        arrangement: body.kind === "fan" ? "ring" : "strip",
        reversed: false,
      },
      led_count: 14,
      connected: true,
      label: "Fan 1",
    }));
    api.getWhiteBalance.mockResolvedValue({ devices: {} });
    window.localStorage.clear();
    patchSnap({ chains: null, lights: null });
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("shows not set up, empty and its parts", async () => {
    await showDevices([
      chain(0, "JAF", "not_set_up", [], 0),
      chain(1, "JARGB 1", "empty"),
      chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96),
    ]);

    const rows = screen.getAllByTestId("chain-row");
    expect(rows).toHaveLength(3);
    const [jaf, jar, jarTwo] = rows as [HTMLElement, HTMLElement, HTMLElement];
    expect(jaf.textContent).toContain("Not set up");
    expect(jar.textContent).toContain("Nothing plugged in");
    expect(jarTwo.textContent).toContain("2 devices");
    expect(within(jarTwo).getByText("Fan 1")).toBeTruthy();
    expect(within(jarTwo).getByText("Fan 2")).toBeTruthy();
    expect(within(jaf).getByRole("button", { name: /^Set up/ })).toBeTruthy();
    expect(within(jar).getByRole("button", { name: /^Set up/ })).toBeTruthy();
    // A set-up header is blinked from its row, and set up again from its Details.
    expect(within(jarTwo).getByRole("button", { name: "Blink JARGB 2" })).toBeTruthy();
    expect(within(jarTwo).queryByRole("button", { name: /^Set up/ })).toBeNull();
    openDetails("JARGB 2");
    expect(within(jarTwo).getByRole("button", { name: /^Set up again/ })).toBeTruthy();
  });

  it("a disconnected board's header row reads Not answering, not Connected", async () => {
    // The daemon lists chains for devices that are not connected, so the row must say so from
    // DeviceInfo.connected instead of appending a literal " · connected" to the sub-line.
    const offline = { ...BOARD, connected: false };
    const chains = [chain(0, "JAF", "not_set_up", [], 0)];
    api.chains.list.mockResolvedValue({ chains });
    patchSnap({
      devices: [offline],
      devicesTotal: 1,
      devicesError: null,
      lights: [],
      lightsError: null,
      chains,
      chainsError: null,
      status: null,
      statusError: null,
    });
    render(<DevicesView />);
    await flush();
    const row = rowOf("JAF");
    expect(row.textContent).toContain("Not answering");
    expect(row.textContent).not.toMatch(/Connected|Not set up/);
  });

  it("Set up again starts the flow for that header", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    openDetails("JARGB 2");
    await act(async () => {
      fireEvent.click(within(rowOf("JARGB 2")).getByRole("button", { name: /^Set up again/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();

    // A flow opened from the row skips the introduction: the session opens at once.
    expect(api.chains.start).toHaveBeenCalledWith(DEVICE, 2);
    const setup = screen.getByRole("dialog", SETUP);
    expect(within(setup).getByText(/JARGB 2/)).toBeTruthy();
    expect(screen.queryByText("Tell the app about your lights.")).toBeNull();
    // It stands over the page (the takeover's overlay), not inside the row: the rows below stay put.
    expect(rowOf("JARGB 2").contains(setup)).toBe(false);
  });

  it("the overlay holds the window while it is open and gives it back", async () => {
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 0)]);
    const held = renderHook(() => useTakeover());
    expect(held.result.current).toBe(false);

    await act(async () => {
      fireEvent.click(within(rowOf("JARGB 1")).getByRole("button", { name: /^Set up/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    expect(held.result.current).toBe(true);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(held.result.current).toBe(false);
  });

  it("Escape on the overlay is Later: it closes, ends the session and writes no Later flag", async () => {
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 0)]);

    await act(async () => {
      fireEvent.click(within(rowOf("JARGB 1")).getByRole("button", { name: /^Set up/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    expect(screen.getByRole("dialog", SETUP)).toBeTruthy();

    await act(async () => {
      fireEvent.keyDown(window, { key: "Escape" });
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(screen.queryByRole("dialog", SETUP)).toBeNull();
    // Later: the session ends, so the header goes back to the length it had.
    expect(api.chains.cancel).toHaveBeenCalledWith(DEVICE, 1, { session: SESSION });
    // The row writes no "Later" for the launch: a row's close is not the takeover's.
    expect(chainLaterThisLaunch()).toBe(false);

    // And the row's key opens the header again whenever the owner asks.
    await act(async () => {
      fireEvent.click(within(rowOf("JARGB 1")).getByRole("button", { name: /^Set up/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    expect(screen.getByRole("dialog", SETUP)).toBeTruthy();
  });

  it("Escape inside the device count puts the value back and leaves the overlay open", async () => {
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 0)]);

    await act(async () => {
      fireEvent.click(within(rowOf("JARGB 1")).getByRole("button", { name: /^Set up/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    // Counting the orange lights, the slide, then the devices step's count (review finding 1).
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Next" }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Next" }));
    });
    await flush(700);

    const count = screen.getByRole("textbox", { name: "Devices on JARGB 1" }) as HTMLInputElement;
    fireEvent.focus(count);
    fireEvent.change(count, { target: { value: "4" } });
    expect(count.value).toBe("4");

    await act(async () => {
      fireEvent.keyDown(count, { key: "Escape" });
      await vi.advanceTimersByTimeAsync(0);
    });

    // Escape was the field's own: the overlay is still open, the typed value is gone and the
    // session was never cancelled.
    expect(screen.getByRole("dialog", SETUP)).toBeTruthy();
    expect(count.value).toBe("1");
    expect(api.chains.cancel).not.toHaveBeenCalled();
  });

  it("a header whose devices mirror each other reads as one light shown several times", async () => {
    const mirror = part(2, 1, "Same lights, shown 8 times", 8, 0, "other");
    mirror.light.copies = 8;
    await showDevices([chain(2, "JARGB 2", "set_up", [mirror], 8)]);

    const row = rowOf("JARGB 2");
    expect(row.textContent).toContain("ARGB header · 8 alike devices");
    expect(row.textContent).toContain("Shown 8 times");
    expect(row.textContent).toContain("8 LEDs");
    expect(within(row).getByRole("list", { name: "Devices on JARGB 2" })).toBeTruthy();
    expect(row.textContent).not.toMatch(/\bparts?\b/i);
    openPart(mirror.label);
    expect(row.textContent).toContain("They all show the same. You cannot set one on its own.");
  });

  it("an empty header says Nothing plugged in, once, and counts no LEDs", async () => {
    await showDevices([chain(1, "JARGB 1", "empty")]);
    const text = rowOf("JARGB 1").textContent ?? "";
    expect(text.match(/Nothing plugged in/g)).toHaveLength(1);
    expect(text).not.toContain("120 LEDs");
  });

  it("a header sized outside the flow says it is not set up, without repeating the count", async () => {
    // A saved size re-applied at start-up is not a chain record (#470). The count cell already
    // shows the LEDs, so the state cell says the one thing that is unknown in the same words as
    // any other unset header, and never calls the devices "parts".
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 8)]);

    const row = rowOf("JARGB 1");
    expect(within(row).getByText("Not set up")).toBeTruthy();
    expect(row.textContent).not.toContain("parts");
    expect(row.textContent).not.toContain("Not checked");
    // The count cell shows the zone's length (120 here, from a different read) and the state cell
    // must not repeat the chain's own 8 LEDs beside it (#486 review).
    expect(row.textContent).toContain("120 LEDs");
    expect(row.textContent).not.toContain("8 LEDs");
    expect(within(row).getByRole("button", { name: /^Set up/ })).toBeTruthy();
  });

  it("a header with no size still says simply not set up", async () => {
    await showDevices([chain(0, "JAF", "not_set_up", [], 0)]);
    const row = rowOf("JAF");
    expect(row.textContent).toContain("Not set up");
    expect(row.textContent).not.toContain("Not checked");
  });

  it("a set up header lists every part with its own controls", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    expect(within(rowOf("JARGB 2")).getAllByTestId("chain-part")).toHaveLength(2);
    for (const name of ["Fan 1", "Fan 2"]) {
      const at = within(openPart(name));
      expect(at.getByRole("button", { name: `Blink ${name}` })).toBeTruthy();
      expect(at.getByRole("textbox", { name: "Name" })).toBeTruthy();
      expect(at.getByRole("radio", { name: "Fan" })).toBeTruthy();
      expect(at.getByRole("radio", { name: "Strip" })).toBeTruthy();
      expect(at.getByRole("radio", { name: "Other" })).toBeTruthy();
      expect(at.getByRole("switch", { name: `Runs the other way, ${name}` })).toBeTruthy();
      expect(at.getByTestId("first-led-notch")).toBeTruthy();
      expect(at.queryByRole("radio", { name: "Ring" })).toBeNull();
    }
  });

  it("renaming a part calls the lights route without opening the flow", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    const field = within(openPart("Fan 1")).getByRole("textbox", { name: "Name" });
    await act(async () => {
      fireEvent.change(field, { target: { value: "Top intake" } });
      fireEvent.keyDown(field, { key: "Enter" });
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(api.lights.patch).toHaveBeenCalledWith(`${DEVICE}#z2p1`, { name: "Top intake" });
    expect(api.chains.start).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog", SETUP)).toBeNull();
  });

  it("finishes a part's rename when the focus leaves the field", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    const field = within(openPart("Fan 1")).getByRole("textbox", { name: "Name" });
    await act(async () => {
      fireEvent.change(field, { target: { value: "Top intake" } });
      fireEvent.blur(field);
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(api.lights.patch).toHaveBeenCalledWith(`${DEVICE}#z2p1`, { name: "Top intake" });
  });

  it("a part with a kind shows Fan, Strip and Other and sends kind", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    const first = openPart("Fan 1");
    await act(async () => {
      fireEvent.click(within(first).getByRole("radio", { name: "Strip" }));
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(api.lights.patch).toHaveBeenCalledWith(`${DEVICE}#z2p1`, { kind: "strip" });
    expect(api.chains.start).not.toHaveBeenCalled();
  });

  it("a part's direction writes to the part alone", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    const second = openPart("Fan 2");
    await act(async () => {
      fireEvent.click(within(second).getByRole("switch"));
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(api.lights.patch.mock.calls).toEqual([[`${DEVICE}#z2p2`, expect.objectContaining({ reversed: true })]]);
  });

  it("keeps LED 1 on its LED when the direction of a part past LED 0 changes", async () => {
    const reversed = { ...FAN_TWO, light: { ...FAN_TWO.light, reversed: true } };
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, reversed], 96)]);

    const second = openPart("Fan 2");
    await act(async () => {
      fireEvent.click(within(second).getByRole("switch"));
      await vi.advanceTimersByTimeAsync(0);
    });

    // Reversed with no saved start, LED 1 was the part's own last LED, and it stays there.
    expect(api.lights.patch.mock.calls).toEqual([[`${DEVICE}#z2p2`, { reversed: false, first_led: 81 }]]);
  });

  it("Blink on a header that is not set up reads Blinking on its row", async () => {
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 120)]);
    openDetails("JARGB 1");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Blink JARGB 1" }));
    });

    expect(rowOf("JARGB 1").querySelector(".rd-dev-row .state")?.textContent).toBe("Blinking");
  });

  it("closes a setup whose header left the list, and does not reopen it", async () => {
    const chains = [chain(1, "JARGB 1", "not_set_up", [], 0)];
    await showDevices(chains);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Set up JARGB 1" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    expect(screen.getByRole("dialog", SETUP)).toBeTruthy();

    api.chains.list.mockResolvedValue({ chains: [] });
    await act(async () => {
      patchSnap({ chains: [] });
    });
    await flush();
    api.chains.list.mockResolvedValue({ chains });
    await act(async () => {
      patchSnap({ chains });
    });
    await flush();

    expect(screen.queryByRole("dialog", SETUP)).toBeNull();
    expect(api.chains.start).toHaveBeenCalledTimes(1);
  });

  it("gives the focus to Details when the key that opened the setup is gone", async () => {
    await showDevices([chain(2, "JARGB 2", "not_set_up", [], 0)]);
    const opener = screen.getByRole("button", { name: "Set up JARGB 2" });
    await act(async () => {
      fireEvent.click(opener);
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    await act(async () => {
      patchSnap({ chains: [chain(2, "JARGB 2", "set_up", [FAN_ONE], 96)] });
    });
    await act(async () => {
      fireEvent.keyDown(window, { key: "Escape" });
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();

    expect(screen.queryByRole("dialog", SETUP)).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Details for JARGB 2" }));
  });

  it("Blink lights only that part's LEDs, and a set-up header's Blink every LED on it", async () => {
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Blink Fan 2" }));
    });
    expect(api.identify).toHaveBeenLastCalledWith(DEVICE, { zone: 2, led: 14, count: 82, stop: false });
    expect(screen.getByText("Blinking")).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Blink JARGB 2" }));
    });
    expect(api.identify).toHaveBeenLastCalledWith(DEVICE, { zone: 2, led: 0, count: 96, stop: false });
    expect(rowOf("JARGB 2").querySelector(".rd-dev-row .state")?.textContent).toBe("Blinking");
  });

  it("closing the setup gives the focus back to the key that opened it, on the row or in Details", async () => {
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 0), chain(2, "JARGB 2", "set_up", [FAN_ONE], 96)]);
    openDetails("JARGB 2");

    for (const name of ["Set up JARGB 1", "Set up again JARGB 2"]) {
      const opener = screen.getByRole("button", { name });
      opener.focus();
      await act(async () => {
        fireEvent.click(opener);
        await vi.advanceTimersByTimeAsync(0);
      });
      await flush();
      await act(async () => {
        fireEvent.keyDown(window, { key: "Escape" });
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.queryByRole("dialog", SETUP)).toBeNull();
      expect(document.activeElement).toBe(opener);
    }
    // The setup's Escape was its own: the Details under it stayed open.
    expect(screen.getByRole("region", { name: "Details for JARGB 2" })).toBeTruthy();
  });

  it("a setup opened from the row counts as that header's one offer", async () => {
    await showDevices([chain(1, "JARGB 1", "not_set_up", [], 0)]);

    await act(async () => {
      fireEvent.click(within(rowOf("JARGB 1")).getByRole("button", { name: /^Set up/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    expect(screen.getByRole("dialog", SETUP)).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.queryByRole("dialog", SETUP)).toBeNull();

    // The header was on screen: the app does not offer it by itself on the next visit to Scenes.
    expect(offeredChains().has(chainKey(DEVICE, 1))).toBe(true);
  });
});

describe("a part a re-setup adds", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    for (const fn of Object.values(api.chains)) fn.mockReset();
    for (const fn of Object.values(api.lights)) fn.mockReset();
    api.getWhiteBalance.mockReset();
    api.getWhiteBalance.mockResolvedValue({ devices: {} });
    api.chains.start.mockResolvedValue({ session: SESSION, restore_to: 120, raised_to: 300 });
    api.chains.light.mockResolvedValue({ ok: true });
    api.chains.cancel.mockResolvedValue({ ok: true });
    api.chains.empty.mockResolvedValue({ ok: true });
    api.chains.list.mockResolvedValue({ chains: [] });
    api.lights.list.mockResolvedValue({ lights: [] });
    window.localStorage.clear();
    patchSnap({ chains: null, lights: null, status: null, statusError: null });
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("appears in the new-light notice", async () => {
    const before = part(2, 1, "Fan 1", 96, 0, "fan");
    const after = [part(2, 1, "Fan 1", 48, 0, "fan"), part(2, 2, "Fan 2", 48, 48, "strip")];
    // The page has seen the parts from before the re-setup: only the new one may be announced.
    window.localStorage.setItem(SEEN_LIGHTS_KEY, JSON.stringify([before.light.id]));

    api.chains.commit.mockResolvedValue({ lights: after, final_leds: 96 });
    api.lights.list.mockResolvedValue({ lights: after });
    api.chains.list.mockResolvedValue({
      chains: [chain(2, "JARGB 2", "set_up", after, 96)],
    });

    api.chains.list.mockResolvedValueOnce({ chains: [chain(2, "JARGB 2", "set_up", [before], 96)] });
    await showDevices([chain(2, "JARGB 2", "set_up", [before], 96)]);
    api.chains.list.mockResolvedValue({ chains: [chain(2, "JARGB 2", "set_up", after, 96)] });
    openDetails("JARGB 2");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /^Set up again/ }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();
    // Count the orange lights (one), slide (the stored 96), then the devices (two).
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Next" }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Next" }));
    });
    const count = screen.getByRole("textbox", { name: "Devices on JARGB 2" });
    await act(async () => {
      fireEvent.change(count, { target: { value: "2" } });
      fireEvent.blur(count);
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Next" }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    await flush();

    // The commit is followed by a read of the lights, so the new part is in the store at once.
    expect(api.lights.list).toHaveBeenCalled();
    expect(getSnap().lights?.map((l) => l.light.id)).toEqual(after.map((l) => l.light.id));
    cleanup();

    // Scenes holds the parts no group has, and its notice names the one it has not seen before.
    const group = {
      id: "g-case",
      name: "Case fans",
      members: [],
      plays: { type: "off" as const },
      mode: "flow_across" as const,
      brightness: 100,
    };
    const scene = { id: "gaming", name: "Gaming", rev: 1, groups: [group] } as Scene;
    sceneRef.current = {
      scene,
      scenes: [scene],
      unassigned: after,
      states: [{ id: group.id, failed: null }],
      edit: () => {},
      setProps: () => {},
      setBrightness: () => {},
      setActive: () => {},
      create: () => {},
      remove: () => {},
      renameScene: () => {},
      undo: () => {},
      redo: () => {},
      canUndo: false,
      canRedo: false,
      error: null,
    };
    render(<ScenesView />);
    await flush();

    const notice = screen.getByRole("region", { name: /Fan 2/ });
    expect(notice.textContent).not.toContain("Fan 1");
  });
});

describe("a header's rows, review round 1 (#715)", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  beforeEach(() => {
    for (const fn of Object.values(api.lights)) fn.mockReset();
    api.getWhiteBalance.mockReset();
    api.getWhiteBalance.mockResolvedValue({ devices: {} });
  });

  it("draws an empty header's bar unlit", async () => {
    vi.useFakeTimers();
    await showDevices([chain(1, "JARGB 1", "empty")]);
    expect(within(rowOf("JARGB 1")).getByRole("img", { name: "JARGB 1: nothing plugged in" }).getAttribute("data-unlit")).toBe("true");
    vi.useRealTimers();
  });

  it("says Not saved on a part whose edit failed", async () => {
    vi.useFakeTimers();
    api.lights.patch.mockRejectedValue(new Error("refused"));
    await showDevices([chain(2, "JARGB 2", "set_up", [FAN_ONE, FAN_TWO], 96)]);
    const part = openPart("Fan 1");
    await act(async () => {
      fireEvent.click(within(part).getByRole("switch"));
    });
    await flush();
    expect(part.querySelector(".state")?.textContent).toBe("Not saved");
    vi.useRealTimers();
  });
});
