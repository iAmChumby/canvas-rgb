import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { PeripheralsView } from "@/views/PeripheralsView";
import { PROFILE_CREATED } from "@/lib/peripherals";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";

// #1205 part 2: a pad in DInput mode is offered its first profile and takes changes like one in
// XInput; a created profile is not claimed to be kept until the controller is restarted.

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

const BLANK_DINPUT =
  "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.";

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
  it("is offered its first profile when it is blank", async () => {
    api.peripheral.mockResolvedValue(detail({ problem: BLANK_DINPUT }));
    render(<PeripheralsView />);
    expect(await screen.findAllByText(BLANK_DINPUT)).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Create a profile" })).toBeTruthy();
    expect(changeSwitch().disabled).toBe(false);
    expect(changeSwitch().getAttribute("aria-checked")).toBe("true");
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("shows its profile and takes changes", async () => {
    const schema = {
      ...empty,
      sections: [
        {
          id: "profiles",
          title: "Profiles",
          properties: [{ key: "profile-1-in-use", label: "Profile 1 in use", kind: "bool", default: false }],
        },
        {
          id: "profile-1",
          title: "Profile 1",
          properties: [
            {
              key: "profile-1-stick-left-start",
              label: "Left stick range start (%)",
              kind: "number",
              min: 0,
              max: 100,
              step: 1,
              default: 0,
            },
          ],
        },
      ],
      read_only: ["profile-1-in-use"],
    };
    api.peripheral.mockResolvedValue(
      detail({
        schema,
        values: {
          "profile-1-in-use": { type: "bool", value: true },
          "profile-1-stick-left-start": { type: "number", value: 0 },
        },
        read_at_ms: Date.now(),
      }),
    );
    render(<PeripheralsView />);
    expect(await screen.findByText("Profile 1 in use")).toBeTruthy();
    expect(screen.queryByText(/DirectInput/)).toBeNull();
    expect(changeSwitch().disabled).toBe(false);
    expect(changeSwitch().getAttribute("aria-checked")).toBe("true");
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

describe("a change the controller did not keep", () => {
  const NOTE = "The controller did not keep the last change.";

  it("stands beside the no-profile sentence on a blank pad, keeping Create a profile and Read again", async () => {
    api.peripheral.mockResolvedValue(detail({ problem: BLANK_DINPUT, change_note: NOTE }));
    render(<PeripheralsView />);
    expect(await screen.findByText(BLANK_DINPUT)).toBeTruthy();
    expect(screen.getByText(NOTE, { selector: '[data-role="change-note"]' })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Create a profile" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByText(/over this connection/)).toBeNull();
  });

  it("stands under the head on a profile page with settings still shown", async () => {
    const schema = {
      ...empty,
      sections: [
        {
          id: "profile-1",
          title: "Profile 1",
          properties: [
            {
              key: "profile-1-stick-left-start",
              label: "Left stick range start (%)",
              kind: "number",
              min: 0,
              max: 100,
              step: 1,
              default: 0,
            },
          ],
        },
      ],
      read_only: [],
    };
    api.peripheral.mockResolvedValue(
      detail({
        schema,
        values: {
          "active-profile": { type: "choice", value: "1" },
          "profile-1-stick-left-start": { type: "number", value: 0 },
        },
        read_at_ms: Date.now(),
        change_note: NOTE,
      }),
    );
    render(<PeripheralsView />);
    expect(await screen.findByText(NOTE, { selector: '[data-role="change-note"]' })).toBeTruthy();
    expect(screen.getByText("Profile 1")).toBeTruthy();
    expect(changeSwitch().disabled).toBe(false);
    expect(changeSwitch().getAttribute("aria-checked")).toBe("true");
  });
});

describe("after Create a profile", () => {
  it("says to restart the controller to check that it kept it", async () => {
    api.peripheral.mockResolvedValue(detail({ problem: BLANK_DINPUT }));
    api.createPeripheralProfile.mockImplementation(async () => {
      api.peripheral.mockResolvedValue(detail({ read_at_ms: Date.now() }));
      return { created: true, mode: "DInput", message: PROFILE_CREATED };
    });
    render(<PeripheralsView />);
    fireEvent.click(await screen.findByRole("button", { name: "Create a profile" }));
    expect(screen.queryByText(PROFILE_CREATED)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Create profile" }));
    expect(await screen.findByText(PROFILE_CREATED)).toBeTruthy();
    expect(screen.queryByText(/written just now/)).toBeNull();
  });
});
