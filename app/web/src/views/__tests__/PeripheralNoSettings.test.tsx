import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { PeripheralsView, UNREAD_POLL_MS } from "@/views/PeripheralsView";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";

// The no-settings panel links to the Help checklist, so the shared ButtonLink needs a router.
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {} }),
  usePathname: () => "/peripherals/",
}));

// A connection that carries no settings (a controller over Bluetooth): the page says so once, in
// the daemon's words, and offers no control that cannot work.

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

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/** Lets the page's promises settle and the clock run `ms`. */
async function tick(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

const WHY =
  "Over Bluetooth the pad sends its buttons, sticks, triggers and battery only. Its profiles, button map and stick ranges can be read and changed through the 2.4G receiver or a USB cable.";

/** A controller as the daemon answers it: with no sections on a connection that has no settings. */
function pad(id: string, over: Partial<PeripheralDetail> = {}, offered = false): PeripheralDetail {
  return {
    info: {
      id,
      name: offered ? "8BitDo Ultimate 2 Wireless (XInput)" : "8BitDo Ultimate 2 Wireless (Bluetooth)",
      vendor: "8BitDo",
      kind: "game_controller",
      adapter: "eightbitdo-ultimate-2",
      serial: "",
      location: offered ? "hid:2dc8:310b" : "ble:2dc8:6012",
      connected: true,
      settings_rev: 0,
    },
    schema: {
      device: id,
      kind: "game_controller",
      sections: offered
        ? [
            {
              id: "profiles",
              title: "Profiles",
              properties: [
                { key: "active-profile", label: "Active profile", description: "", kind: { type: "choice", options: ["1"], default: "1" } },
              ],
            },
          ]
        : [],
      read_only: [],
      unreported: [],
    } as unknown as PeripheralDetail["schema"],
    values: {},
    access: { reads: true, writes: true },
    problem: offered ? "The device's settings have not been read yet." : WHY,
    ...over,
  };
}

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
});

function serve(id: string, detail: () => Promise<PeripheralDetail>) {
  api.peripherals.mockResolvedValue({ peripherals: [pad(id).info] });
  api.peripheral.mockImplementation(detail);
}

const toggle = (name: string) => screen.getByRole("switch", { name }) as HTMLButtonElement;

describe("a connection with no settings", () => {
  it("says why once, and promises no read", async () => {
    serve("pad:why", async () => pad("pad:why"));
    render(<PeripheralsView />);
    expect(await screen.findAllByText(WHY)).toHaveLength(1);
    expect(screen.queryByText(/Not read yet/, { selector: "p" })).toBeNull();
    expect(screen.queryByText(/read while you are away/)).toBeNull();
    expect(document.querySelector('[data-role="problem"]')).toBeNull();
    expect(document.querySelector('[data-role="read-at"]')?.getAttribute("data-empty")).toBe("true");
    expect(screen.queryByText("RGB rings")).toBeNull();
  });

  it("offers no Change and no Read again, and keeps Read for the battery", async () => {
    serve("pad:keys", async () => pad("pad:keys"));
    render(<PeripheralsView />);
    await screen.findByText(WHY);
    const change = toggle("Change settings on this peripheral");
    expect(change.disabled).toBe(true);
    // The saved access says writes are on; the switch does not claim a change can be made.
    expect(change.getAttribute("aria-checked")).toBe("false");
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(true);
    expect(toggle("Read settings from this peripheral").disabled).toBe(false);
    expect(api.putPeripheralAccess).not.toHaveBeenCalled();
  });

  it("says the same with reads off, without offering to read the settings", async () => {
    serve("pad:off", async () => pad("pad:off", { access: { reads: false, writes: false } }));
    render(<PeripheralsView />);
    await screen.findByText(WHY);
    expect(screen.queryByText(/settings are read only when you turn reading on/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Turn on reading" })).toBeNull();
  });

  it("notices the controller moving to a connection that has settings", async () => {
    vi.useFakeTimers();
    const id = "pad:moves";
    let answer = pad(id);
    serve(id, async () => answer);
    render(<PeripheralsView />);
    await tick(50);
    expect(screen.queryByText(WHY)).not.toBeNull();
    answer = pad(id, {}, true);
    await tick(UNREAD_POLL_MS);
    expect(screen.queryByText(WHY)).toBeNull();
    expect(toggle("Change settings on this peripheral").disabled).toBe(false);
    for (const call of api.peripheral.mock.calls) expect(call).toEqual([id]);
  });

  it("a mouse with no sections gets neutral advice, not pad advice (#580 C3)", async () => {
    const mouse = pad("mouse:none", {
      info: { ...pad("mouse:none").info, name: "Fake Mouse", kind: "mouse", adapter: "fake-attack-shark-x6" },
      problem: "This mouse does not report settings over this connection.",
    });
    api.peripherals.mockResolvedValue({ peripherals: [mouse.info] });
    api.peripheral.mockResolvedValue(mouse);
    render(<PeripheralsView />);
    expect(
      await screen.findByText("The mouse's settings cannot be read or changed over this connection."),
    ).toBeTruthy();
    expect(screen.queryByText(/XInput mode/)).toBeNull();
    expect(screen.queryByText(/this pad/)).toBeNull();
  });

  it("shows one plain sentence on Bluetooth, kept values disabled with their read time and connection, and the connections table (#1155)", async () => {
    const readAt = Date.now() - 3 * 60_000;
    const btPad = pad(
      "eightbitdo-ultimate-2:2dc8",
      {
        info: {
          id: "eightbitdo-ultimate-2:2dc8",
          name: "8BitDo Ultimate 2 Wireless",
          vendor: "8BitDo",
          kind: "game_controller",
          adapter: "eightbitdo-ultimate-2",
          serial: "",
          location: "ble:2dc8:6012",
          connected: true,
          settings_rev: 0,
          connection: "bluetooth",
          connections: [
            { kind: "receiver_or_cable", supported: true, buttons_sticks: true, battery: "coarse", read_settings: true, change_settings: true, rings: true, tried: true },
            { kind: "bluetooth", supported: true, buttons_sticks: true, battery: "exact", read_settings: false, change_settings: false, rings: false, tried: true },
            { kind: "dinput", supported: true, buttons_sticks: false, battery: "none", read_settings: false, change_settings: false, rings: false, tried: false },
          ],
        },
        values: { "active-profile": { type: "choice", value: "1" } },
        read_at_ms: readAt as unknown as bigint,
        read_from: "receiver_or_cable",
        problem: WHY,
      },
      true,
    );
    api.peripherals.mockResolvedValue({ peripherals: [btPad.info] });
    api.peripheral.mockResolvedValue(btPad);
    render(<PeripheralsView />);
    expect(await screen.findAllByText(WHY)).toHaveLength(1);
    expect(screen.getByText("Connected over Bluetooth")).toBeTruthy();
    expect(document.querySelector('[data-role="read-at"]')?.textContent).toContain(
      "Read 3 min ago, over 2.4G receiver or cable",
    );
    expect(screen.getByText("What each connection can do")).toBeTruthy();
    expect(screen.getByText("Not tried")).toBeTruthy();
    expect(screen.getByText("Rough level")).toBeTruthy();
    expect(screen.getByText("Exact")).toBeTruthy();
    expect(screen.getByText("DirectInput mode")).toBeTruthy();
    expect(screen.getByRole("columnheader", { name: "RGB rings" })).toBeTruthy();
    expect(screen.queryByText("2.4G receiver (no controller)")).toBeNull();
    expect(screen.queryByRole("cell", { name: "2.4G receiver" })).toBeNull();
    expect(toggle("Change settings on this peripheral").disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(true);
    // RGB rings panel is not shown as active over Bluetooth.
    expect(screen.queryByText("RGB rings", { selector: "h2, h3" })).toBeNull();
    // On Bluetooth the table stands above the kept settings sections.
    const tableHeading = screen.getByText("What each connection can do");
    const profilesHeading = screen.getByText("Profiles");
    expect(
      tableHeading.compareDocumentPosition(profilesHeading) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("keeps the connections table behind the connection in use when it can change settings (#1155)", async () => {
    const readAt = Date.now() - 2 * 60_000;
    const rxPad = pad(
      "eightbitdo-ultimate-2:2dc8",
      {
        info: {
          id: "eightbitdo-ultimate-2:2dc8",
          name: "8BitDo Ultimate 2 Wireless",
          vendor: "8BitDo",
          kind: "game_controller",
          adapter: "eightbitdo-ultimate-2",
          serial: "",
          location: "hid:2dc8:310b",
          connected: true,
          settings_rev: 0,
          connection: "receiver_or_cable",
          connections: [
            { kind: "receiver_or_cable", supported: true, buttons_sticks: true, battery: "coarse", read_settings: true, change_settings: true, rings: true, tried: true },
            { kind: "receiver", supported: true, buttons_sticks: false, battery: "none", read_settings: false, change_settings: false, rings: false, tried: true },
            { kind: "bluetooth", supported: true, buttons_sticks: true, battery: "exact", read_settings: false, change_settings: false, rings: false, tried: true },
            { kind: "dinput", supported: true, buttons_sticks: false, battery: "none", read_settings: false, change_settings: false, rings: false, tried: false },
          ],
        },
        values: { "active-profile": { type: "choice", value: "1" } },
        read_at_ms: readAt as unknown as bigint,
        read_from: "receiver_or_cable",
        problem: null,
      },
      true,
    );
    api.peripherals.mockResolvedValue({ peripherals: [rxPad.info] });
    api.peripheral.mockResolvedValue(rxPad);
    render(<PeripheralsView />);
    expect(await screen.findByText("Profiles")).toBeTruthy();
    expect(screen.queryByText("What each connection can do")).toBeNull();
    const key = screen.getByRole("button", { name: /^Connected over/ });
    expect(key.getAttribute("aria-expanded")).toBe("false");
    await act(async () => {
      key.click();
    });
    expect(key.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("What each connection can do")).toBeTruthy();
    expect(screen.getByRole("columnheader", { name: "RGB rings" })).toBeTruthy();
    expect(screen.queryByRole("cell", { name: "2.4G receiver" })).toBeNull();
  });

  it("shows Not connected with kept values disabled when unplugged (#1155)", async () => {
    const readAt = Date.now() - 5 * 60_000;
    const offlinePad = pad(
      "eightbitdo-ultimate-2:2dc8",
      {
        info: {
          id: "eightbitdo-ultimate-2:2dc8",
          name: "8BitDo Ultimate 2 Wireless",
          vendor: "8BitDo",
          kind: "game_controller",
          adapter: "eightbitdo-ultimate-2",
          serial: "",
          location: "hid:2dc8",
          connected: false,
          settings_rev: 0,
          connection: null,
          connections: [
            { kind: "receiver_or_cable", supported: true, buttons_sticks: true, battery: "coarse", read_settings: true, change_settings: true, rings: true, tried: true },
          ],
        },
        values: { "active-profile": { type: "choice", value: "1" } },
        read_at_ms: readAt as unknown as bigint,
        read_from: "receiver_or_cable",
        problem: null,
      },
      true,
    );
    api.peripherals.mockResolvedValue({ peripherals: [offlinePad.info] });
    api.peripheral.mockResolvedValue(offlinePad);
    render(<PeripheralsView />);
    expect(await screen.findByText(/Read 5 min ago, over 2\.4G receiver or cable/)).toBeTruthy();
    expect(screen.getByText("Not connected")).toBeTruthy();
    expect(toggle("Change settings on this peripheral").disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement).disabled).toBe(true);
    expect(toggle("Read settings from this peripheral").disabled).toBe(false);
  });

  it("offers Create a profile when blank on receiver or cable, asks inline with exact words, and never offers it over Bluetooth or with a profile (#1172)", async () => {
    const noProfileSentence =
      "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.";
    const blankPad = pad("eightbitdo-ultimate-2:2dc8", {
      info: {
        ...pad("eightbitdo-ultimate-2:2dc8", {}, true).info,
        connection: "receiver_or_cable",
      },
      problem: noProfileSentence,
    });
    const createdPad = pad(
      "eightbitdo-ultimate-2:2dc8",
      {
        info: {
          ...pad("eightbitdo-ultimate-2:2dc8", {}, true).info,
          connection: "receiver_or_cable",
        },
        values: { "active-profile": { type: "choice", value: "1" } },
        problem: null,
      },
      true,
    );
    let current = blankPad;
    api.peripherals.mockResolvedValue({ peripherals: [blankPad.info] });
    api.peripheral.mockImplementation(async () => current);
    api.createPeripheralProfile.mockImplementation(async () => {
      current = createdPad;
      return { created: true, mode: "DInput", backup: "copy.txt", message: "ok" };
    });

    render(<PeripheralsView />);
    expect(await screen.findByText(noProfileSentence)).toBeTruthy();
    const askKey = screen.getByRole("button", { name: "Create a profile" }) as HTMLButtonElement;
    expect(askKey.disabled).toBe(false);

    await act(async () => {
      askKey.click();
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(
      screen.getByText(
        "This saves a default profile to the controller for the mode it is in (DInput). It stays on the controller. canvas-rgb keeps a copy of what was there first.",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();

    await act(async () => {
      screen.getByRole("button", { name: "Cancel" }).click();
    });
    expect(screen.getByText(noProfileSentence)).toBeTruthy();
    expect(api.createPeripheralProfile).not.toHaveBeenCalled();

    await act(async () => {
      screen.getByRole("button", { name: "Create a profile" }).click();
    });
    await act(async () => {
      screen.getByRole("button", { name: "Create profile" }).click();
    });
    expect(api.createPeripheralProfile).toHaveBeenCalledTimes(1);
    expect(api.createPeripheralProfile).toHaveBeenCalledWith("eightbitdo-ultimate-2:2dc8", { dry_run: false });
    expect(await screen.findByText("Profiles")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create a profile" })).toBeNull();
  });

  it("reads the controller again after a failed create and keeps the failure on the page (#1172)", async () => {
    const id = "eightbitdo-ultimate-2:2dc8";
    const blankPad = pad(id, {
      info: { ...pad(id, {}, true).info, connection: "receiver_or_cable" },
      problem:
        "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.",
    });
    const partly = pad(
      id,
      {
        info: { ...pad(id, {}, true).info, connection: "receiver_or_cable" },
        values: { "active-profile": { type: "choice", value: "1" } },
        problem: null,
      },
      true,
    );
    let current = blankPad;
    api.peripherals.mockResolvedValue({ peripherals: [blankPad.info] });
    api.peripheral.mockImplementation(async () => current);
    const failure = "The controller's profile may be partly written.";
    api.createPeripheralProfile.mockImplementation(async () => {
      current = partly;
      throw new Error(failure);
    });

    render(<PeripheralsView />);
    const askKey = await screen.findByRole("button", { name: "Create a profile" });
    await act(async () => {
      askKey.click();
    });
    await act(async () => {
      screen.getByRole("button", { name: "Create profile" }).click();
    });
    expect(api.peripheral).toHaveBeenLastCalledWith(id, { fresh: true });
    expect(await screen.findByText(failure, { exact: false })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create a profile" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Create profile" })).toBeNull();
  });

  it("never offers Create a profile over Bluetooth or when the mode is unknown (#1172)", async () => {
    const unknownMode = pad("eightbitdo-ultimate-2:2dc8", {
      info: {
        ...pad("eightbitdo-ultimate-2:2dc8", {}, true).info,
        connection: "receiver_or_cable",
      },
      problem:
        "This controller has no saved profile for the mode it is in, so there are no settings to show and its ring lights cannot be set.",
    });
    api.peripherals.mockResolvedValue({ peripherals: [unknownMode.info] });
    api.peripheral.mockResolvedValue(unknownMode);
    render(<PeripheralsView />);
    expect(await screen.findByText(unknownMode.problem!)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create a profile" })).toBeNull();
  });

  it("keeps Change enabled when blank on receiver or cable with writes off so the person is not deadlocked (#1172)", async () => {
    const noProfileSentence =
      "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.";
    const blankWritesOff = pad("eightbitdo-ultimate-2:2dc8", {
      info: {
        ...pad("eightbitdo-ultimate-2:2dc8", {}, true).info,
        connection: "receiver_or_cable",
      },
      access: { reads: true, writes: false },
      problem: noProfileSentence,
    });
    api.peripherals.mockResolvedValue({ peripherals: [blankWritesOff.info] });
    api.peripheral.mockResolvedValue(blankWritesOff);
    render(<PeripheralsView />);
    expect(await screen.findByText(noProfileSentence)).toBeTruthy();
    const change = screen.getByRole("switch", { name: "Change settings on this peripheral" }) as HTMLButtonElement;
    expect(change.disabled).toBe(false);
    expect(change.getAttribute("aria-checked")).toBe("false");
    const askKey = screen.getByRole("button", { name: "Create a profile" }) as HTMLButtonElement;
    expect(askKey.disabled).toBe(true);
  });
});
