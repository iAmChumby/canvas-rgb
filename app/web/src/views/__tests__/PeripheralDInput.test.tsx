import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { PeripheralsView } from "@/views/PeripheralsView";
import { DINPUT_CANNOT_SAVE, PROFILE_CREATED } from "@/lib/peripherals";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";

// #1205: a pad in DInput mode is never written. A blank one is offered no profile, one with a
// profile is shown and takes no change, and a created profile is not claimed to be kept.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {} }),
  usePathname: () => "/peripherals/",
}));

const { api } = vi.hoisted(() => ({
  api: {
    peripherals: vi.fn(),
    peripheral: vi.fn(),
    patchPeripheral: vi.fn(),
    putPeripheralAccess: vi.fn(),
    peripheralRead: vi.fn(),
    createPeripheralProfile: vi.fn(),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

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

afterEach(cleanup);

const BLANK_DINPUT = `${DINPUT_CANNOT_SAVE} It has no saved profile for this mode, so there are no settings to show.`;

const info = {
  id: "eightbitdo-ultimate-2:2dc8",
  name: "8BitDo Ultimate 2 Wireless",
  vendor: "8BitDo",
  kind: "game_controller",
  adapter: "eightbitdo-ultimate-2",
  serial: "",
  location: "hid:2dc8:310b",
  connected: true,
  connection: "receiver_or_cable",
  settings_rev: 0,
};

const empty = { device: info.id, kind: "game_controller", sections: [], read_only: [], unreported: [] };

function detail(over: Record<string, unknown>): PeripheralDetail {
  return {
    info,
    schema: empty,
    values: {},
    access: { reads: true, writes: true },
    problem: null,
    ...over,
  } as unknown as PeripheralDetail;
}

const changeSwitch = () =>
  screen.getByRole("switch", { name: "Change settings on this peripheral" }) as HTMLButtonElement;

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
  api.peripherals.mockResolvedValue({ peripherals: [info] });
});

describe("a controller in DInput mode", () => {
  it("is offered no profile when it is blank", async () => {
    api.peripheral.mockResolvedValue(detail({ problem: BLANK_DINPUT }));
    render(<PeripheralsView />);
    expect(await screen.findAllByText(BLANK_DINPUT)).toHaveLength(1);
    expect(screen.queryByRole("button", { name: /Create/ })).toBeNull();
    expect(changeSwitch().disabled).toBe(true);
    // The pad can be asked again once it is in another mode.
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("shows its profile and takes no change", async () => {
    const schema = {
      ...empty,
      sections: [
        {
          id: "profiles",
          title: "Profiles",
          properties: [{ key: "profile-1-in-use", label: "Profile 1 in use", kind: "bool", default: false }],
        },
      ],
      read_only: ["profile-1-in-use"],
    };
    api.peripheral.mockResolvedValue(
      detail({
        schema,
        values: { "profile-1-in-use": { type: "bool", value: true } },
        problem: DINPUT_CANNOT_SAVE,
        read_at_ms: Date.now(),
      }),
    );
    render(<PeripheralsView />);
    expect(await screen.findByText(DINPUT_CANNOT_SAVE, { selector: '[data-role="problem"]' })).toBeTruthy();
    expect(screen.getByText("Profile 1 in use")).toBeTruthy();
    expect(changeSwitch().disabled).toBe(true);
    expect(changeSwitch().getAttribute("aria-checked")).toBe("false");
  });
});

describe("kept values whose mode is not known", () => {
  it("are shown, leave the Change switch as it is, and say why", async () => {
    const why =
      "canvas-rgb does not know which mode this controller was in when these settings were read, so they cannot be changed. Press Read again.";
    const schema = {
      ...empty,
      sections: [
        {
          id: "profiles",
          title: "Profiles",
          properties: [{ key: "profile-1-in-use", label: "Profile 1 in use", kind: "bool", default: false }],
        },
      ],
      read_only: ["profile-1-in-use"],
    };
    api.peripheral.mockResolvedValue(
      detail({ schema, values: { "profile-1-in-use": { type: "bool", value: true } }, problem: why, read_at_ms: Date.now() }),
    );
    render(<PeripheralsView />);
    expect(await screen.findByText(why, { selector: '[data-role="problem"]' })).toBeTruthy();
    // Writes are on, ring writes included, so the switch says so and can turn them off.
    expect(changeSwitch().disabled).toBe(false);
    expect(changeSwitch().getAttribute("aria-checked")).toBe("true");
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("the table of connections in DInput mode", () => {
  it("says no change and no rings for the connection in use", async () => {
    const ability = {
      supported: true,
      tried: true,
      buttons_sticks: true,
      battery: "rough",
      read_settings: true,
      change_settings: true,
      rings: true,
    };
    const connections = [{ kind: "receiver_or_cable", ...ability }];
    api.peripheral.mockResolvedValue(detail({ info: { ...info, connections }, problem: BLANK_DINPUT }));
    render(<PeripheralsView />);
    await screen.findByText(BLANK_DINPUT);
    const cells = within(screen.getByRole("table")).getAllByRole("cell").map((cell) => cell.textContent);
    // Connection, buttons and sticks, battery, read, change, rings.
    expect(cells.slice(3)).toEqual(["Yes", "No", "No"]);
    expect(screen.getByText(/save a profile for DirectInput mode in 8BitDo's own app/)).toBeTruthy();
  });
});

describe("after Create a profile", () => {
  it("says to restart the controller to check that it kept it", async () => {
    const why =
      "This controller has no saved profile for the mode it is in (XInput), so there are no settings to show and its ring lights cannot be set.";
    api.peripheral.mockResolvedValue(detail({ problem: why }));
    api.createPeripheralProfile.mockImplementation(async () => {
      api.peripheral.mockResolvedValue(detail({ read_at_ms: Date.now() }));
      return { created: true, mode: "XInput", message: PROFILE_CREATED };
    });
    render(<PeripheralsView />);
    fireEvent.click(await screen.findByRole("button", { name: "Create a profile" }));
    expect(screen.queryByText(PROFILE_CREATED)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Create profile" }));
    expect(await screen.findByText(PROFILE_CREATED)).toBeTruthy();
    expect(screen.queryByText(/written just now/)).toBeNull();
  });
});
