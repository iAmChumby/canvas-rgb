import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// The page reads the store; the card is rendered from a row handed to it. These tests are about
// what a fan-speed source offers and what the preview does with it (#738), and the empty list
// (#747).
const world = vi.hoisted(() => ({
  state: {} as Record<string, unknown>,
  refreshDisplays: vi.fn(async () => {}),
}));

vi.mock("@/lib/store", () => ({
  useSnap: (sel: (s: Record<string, unknown>) => unknown) => sel(world.state),
  refreshDisplays: world.refreshDisplays,
  retryDisplays: vi.fn(),
  SLOW_POLL_MS: 30_000,
}));

vi.mock("@/lib/endpoints", () => ({ api: {} }));

import { NotifyHost } from "@/components/Notify";
import { DisplaysView } from "@/views/DisplaysView";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { FansStatus } from "@/proto/FansStatus";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: true,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterEach(cleanup);

beforeEach(() => {
  world.refreshDisplays.mockClear();
});

const fans: FansStatus = {
  chip: null,
  hardware_watchdog: null,
  headers: [
    {
      id: "cpu_fan",
      label: "CPU fan",
      rpm: 2400,
      pwm_percent: null,
      mode: { mode: "fixed", percent: 40 },
      on_bios: false,
      override_reason: null,
      available: true,
      override_available: null,
    },
  ],
  temps: [{ source: { type: "cpu" }, label: "CPU", celsius: 50 }],
  active_profile: "Default",
  profiles: ["Default"],
  floor_percent: 0,
  hot: [],
  chip_checked: false,
  gpu_fans_without_board: false,
};

function display(
  over: Partial<DisplayStatus["config"]> = {},
  shown: DisplayStatus["shown"] = { value: 2400, decimals: 0, unit: "celsius", mode: "fan_rpm", blink: false },
  saved?: boolean,
): DisplayStatus {
  return {
    info: {
      id: "disp:one",
      name: "CHIONE Digital Display",
      digits: 4,
      max_decimals: 1,
      modes: ["temperature", "fan_rpm"],
      connected: true,
      blocked_by: null,
    },
    config: {
      device: "disp:one",
      source: { kind: "fan_rpm", header: "cpu_fan" },
      unit: "fahrenheit",
      decimals: 0,
      blink_above: null,
      ...over,
    },
    shown,
    saved,
  };
}

/** The config a found display is listed with before anything is saved for it. */
const DEFAULT_CONFIG: Partial<DisplayStatus["config"]> = {
  source: { kind: "cpu_temp" },
  unit: "celsius",
  decimals: 1,
  blink_above: null,
};

function page(rows: DisplayStatus[]) {
  world.state = {
    displays: rows,
    displaysError: null,
    displaysUnsupported: false,
    fans,
    fansError: null,
    pending: [],
    statusError: null,
  };
  return render(<DisplaysView />);
}

describe("a fan-speed display (#738)", () => {
  it("is not turned into Fahrenheit and still reads RPM", () => {
    page([display()]);
    // 2400 rpm stays 2400: the old preview did 2400 * 9 / 5 + 32.
    expect(screen.getByRole("img", { name: "Would show 2400 RPM" })).toBeTruthy();
    expect(screen.queryByRole("img", { name: /4352/ })).toBeNull();
  });

  it("offers no temperature unit and no decimals", () => {
    page([display()]);
    expect(screen.queryByRole("radiogroup", { name: /unit/ })).toBeNull();
    expect(screen.queryByRole("radiogroup", { name: /decimals/ })).toBeNull();
  });

  it("prints the blink threshold in RPM", () => {
    page([display({ blink_above: 2000 })]);
    const input = screen.getByLabelText("The blink threshold");
    expect(input.parentElement?.textContent).toContain("RPM");
    expect(input.parentElement?.textContent).not.toContain("°");
  });

  it("hides fan RPM preview and current reading while the fan test is judging (#1146)", () => {
    world.state = {
      displays: [display()],
      displaysError: null,
      displaysUnsupported: false,
      fans: {
        ...fans,
        test: { phase: "asking", step: 2, steps: 8, message: null, results: [] },
      },
      fansError: null,
      pending: [],
      statusError: null,
    };
    render(<DisplaysView />);
    expect(screen.queryByRole("img", { name: /2400/ })).toBeNull();
    expect(document.querySelector(".readout-now")?.textContent).toContain("—");
    expect(document.querySelector(".readout-now")?.textContent).not.toContain("2400");
  });

  it("keeps Unit and Decimals for a temperature, and converts that one", () => {
    page([
      display({ source: { kind: "cpu_temp" }, unit: "fahrenheit", decimals: 1 }),
    ]);
    expect(screen.getByRole("radiogroup", { name: /unit/ })).toBeTruthy();
    expect(screen.getByRole("radiogroup", { name: /decimals/ })).toBeTruthy();
    // 50 °C is 122 °F: a temperature is converted.
    expect(screen.getByRole("img", { name: "Would show 122 °F" })).toBeTruthy();
  });
});

describe("the Blink at control (#740)", () => {
  it("is a check box that waits for Save, not a switch", () => {
    page([display()]);
    expect(screen.getByRole("checkbox", { name: /blinks/ })).toBeTruthy();
    expect(screen.queryByRole("switch", { name: /blinks/ })).toBeNull();
  });
});

describe("Stop driving (#737)", () => {
  it("is offered on a display that shows nothing, which may still have a saved setup", () => {
    // A saved display whose sensor reads nothing is listed with shown: null, like one never saved.
    page([display({}, null)]);
    expect(screen.getByRole("button", { name: "Stop driving" })).toBeTruthy();
  });

  it("says a display that shows a value has its source forgotten", () => {
    page([display()]);
    fireEvent.click(screen.getByRole("button", { name: "Stop driving" }));
    expect(screen.getByText(/Its saved\s+source/)).toBeTruthy();
  });

  it("a forgotten display can be put back with one undo (#473 row 3)", async () => {
    const held = display().config;
    const remove = vi.fn().mockResolvedValue({ ok: true });
    const put = vi.fn().mockResolvedValue({ ...held, rev: 1 });
    (api as unknown as Record<string, unknown>).deleteDisplay = remove;
    (api as unknown as Record<string, unknown>).putDisplay = put;
    (api as unknown as Record<string, unknown>).displays = vi.fn().mockResolvedValue([display(DEFAULT_CONFIG, null, false)]);
    world.state = {
      displays: [display()],
      displaysError: null,
      displaysUnsupported: false,
      fans,
      fansError: null,
      pending: [],
      statusError: null,
    };
    render(
      <>
        <DisplaysView />
        <NotifyHost />
      </>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Stop driving" }));
    fireEvent.click(screen.getByRole("button", { name: "Stop and forget" }));

    await waitFor(() => expect(remove).toHaveBeenCalledWith("disp:one"));
    expect(await screen.findByText(/Forgot CHIONE Digital Display's setup/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(put.mock.calls[0]?.[0]).toBe("disp:one");
    expect(put.mock.calls[0]?.[1]).toEqual(held);
  });

  it("an undo leaves a new setup of the same display alone (#473)", async () => {
    const held = display().config;
    const remove = vi.fn().mockResolvedValue({ ok: true });
    const put = vi.fn().mockResolvedValue({ ...held, rev: 1 });
    (api as unknown as Record<string, unknown>).deleteDisplay = remove;
    (api as unknown as Record<string, unknown>).putDisplay = put;
    (api as unknown as Record<string, unknown>).displays = vi.fn().mockResolvedValue([display({ decimals: 0 }, null, true)]);
    world.state = {
      displays: [display()],
      displaysError: null,
      displaysUnsupported: false,
      fans,
      fansError: null,
      pending: [],
      statusError: null,
    };
    render(
      <>
        <DisplaysView />
        <NotifyHost />
      </>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Stop driving" }));
    fireEvent.click(screen.getByRole("button", { name: "Stop and forget" }));

    await waitFor(() => expect(remove).toHaveBeenCalledWith("disp:one"));
    expect(await screen.findByText(/Forgot CHIONE Digital Display's setup/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    expect(await screen.findByText(/has a new setup now/)).toBeTruthy();
    expect(put).not.toHaveBeenCalled();
  });

  it("calls a 404 from Stop nothing to forget, not a failure", async () => {
    const failure = new ApiFailure(404, "not_found", "no saved config for display");
    (api as unknown as Record<string, unknown>).deleteDisplay = vi.fn().mockRejectedValue(failure);
    // The default config a found display is listed with: nothing stored, so "if it has one".
    page([display(DEFAULT_CONFIG, null, false)]);
    fireEvent.click(screen.getByRole("button", { name: "Stop driving" }));
    expect(screen.getByText(/if it has one/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop and forget" }));
    expect(await screen.findByText("Nothing was saved for this display, so there was nothing to forget.")).toBeTruthy();
    expect(screen.queryByText(/Stop failed/)).toBeNull();
  });

  it("offers Try again on the failed save line, and the key saves again", async () => {
    const put = vi
      .fn()
      .mockRejectedValueOnce(new Error("the write was refused"))
      .mockResolvedValue(undefined);
    (api as unknown as Record<string, unknown>).putDisplay = put;
    page([display({}, null)]);
    // The stored config is saved already (#920 A-053): an edit is what Save is pressed for.
    fireEvent.click(screen.getByRole("checkbox", { name: /blinks/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "Try again" })).toBeTruthy();
    expect(screen.getByText(/Save failed:/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await vi.waitFor(() => expect(put).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(world.refreshDisplays).toHaveBeenCalled());
  });

  it("keeps the raw error behind Details and on Copy error, never on the line (#794)", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const failure = new ApiFailure(500, "internal", "Couldn't save this display's settings.", undefined, undefined, {
      details: "Access is denied. (os error 5)",
    });
    (api as unknown as Record<string, unknown>).putDisplay = vi.fn().mockRejectedValue(failure);
    page([display({}, null)]);
    fireEvent.click(screen.getByRole("checkbox", { name: /blinks/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText(/Save failed:/)).toBeTruthy();
    expect(screen.queryByText(/os error/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Details" }));
    expect(screen.getByText("Access is denied. (os error 5)")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Copy error" }));
    await vi.waitFor(() => expect(writeText).toHaveBeenCalled());
    expect(writeText.mock.calls[0]![0]).toContain("Access is denied. (os error 5)");
  });
});

describe("a source the list no longer offers (#920 A-072)", () => {
  it("shows nothing chosen, and Save writes the held source back unchanged", async () => {
    const put = vi.fn().mockResolvedValue(undefined);
    (api as unknown as Record<string, unknown>).putDisplay = put;
    // The saved source names a fan header the fan read no longer lists.
    page([display({ source: { kind: "fan_rpm", header: "gone_fan" } })]);
    const trigger = screen.getByRole("combobox", { name: /source/i });
    expect(trigger.querySelector('.select-value span[data-on="true"]')).toBeNull();
    // An unrelated edit enables Save: saving must still write the held source back.
    fireEvent.click(screen.getByRole("checkbox", { name: /blinks/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(put).toHaveBeenCalled());
    const saved = put.mock.calls[0]![1] as DisplayStatus["config"];
    expect(saved.source).toEqual({ kind: "fan_rpm", header: "gone_fan" });
  });
});

describe("a display that is not connected (#920 A-053, A-146)", () => {
  it("clears Unsaved for an unplugged display whose default config is saved", () => {
    // The daemon says a config is stored (`saved: true`) even though the head is unplugged and
    // shows nothing, and even though the stored config is exactly the default one.
    const base = display(DEFAULT_CONFIG, null, true);
    page([{ ...base, info: { ...base.info, digits: 0, connected: false, name: "display not found", modes: [] } }]);
    expect(screen.getByText("Unsaved").getAttribute("data-on")).toBe("false");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("clears Unsaved for a display held by another app whose default config is saved", () => {
    const base = display(DEFAULT_CONFIG, null, true);
    page([{ ...base, info: { ...base.info, blocked_by: "CHIONE_DisplayControl" } }]);
    expect(screen.getByText("Unsaved").getAttribute("data-on")).toBe("false");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("still marks a found display that was never saved as Unsaved", () => {
    // The default config a newly found display is listed with, never written (`saved: false`).
    page([display(DEFAULT_CONFIG, null, false)]);
    expect(screen.getByText("Unsaved").getAttribute("data-on")).toBe("true");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("falls back to what the head shows with an older daemon that sends no saved", () => {
    // No `saved` field: main's rule. A head showing a value has a stored config; a blank one
    // is marked Unsaved even when its config is not the default.
    page([display({}, null)]);
    expect(screen.getByText("Unsaved").getAttribute("data-on")).toBe("true");
  });

  it("says Stop forgets the saved source of a stored display that shows nothing", () => {
    page([display(DEFAULT_CONFIG, null, true)]);
    fireEvent.click(screen.getByRole("button", { name: "Stop driving" }));
    expect(screen.getByText(/Its saved\s+source/)).toBeTruthy();
  });

  it("marks an edit on a saved, unplugged display as Unsaved again", () => {
    page([display(DEFAULT_CONFIG, null, true)]);
    fireEvent.click(screen.getByRole("checkbox", { name: /blinks/ }));
    expect(screen.getByText("Unsaved").getAttribute("data-on")).toBe("true");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("says not connected instead of 0 digits for a display whose digits are unknown", () => {
    const base = display({}, null);
    page([{ ...base, info: { ...base.info, digits: 0, connected: false, name: "display not found", modes: [] } }]);
    const readout = document.querySelector(".digit-readout");
    expect(readout?.textContent).toContain("Not connected");
    expect(document.body.textContent).not.toContain("0 digits");
    expect(document.body.textContent).not.toContain("does not fit");
  });

  it("shows no connected count while the displays have not been read", () => {
    world.state = {
      displays: null,
      displaysError: null,
      displaysUnsupported: false,
      fans,
      fansError: null,
      pending: [],
      statusError: null,
    };
    render(<DisplaysView />);
    expect(document.body.textContent).not.toContain("0 connected");
  });

  it("shows no connected count when the displays could not be read", () => {
    world.state = {
      displays: null,
      displaysError: "the read failed",
      displaysUnsupported: false,
      fans,
      fansError: null,
      pending: [],
      statusError: null,
    };
    render(<DisplaysView />);
    expect(screen.getByText("The displays could not be read")).toBeTruthy();
    expect(document.body.textContent).not.toContain("0 connected");
  });
});

describe("the empty list (#747)", () => {
  it("says no display was found and offers a read again", () => {
    page([]);
    expect(screen.getByText("No display found")).toBeTruthy();
    expect(screen.getByText("Plug in a display, then check again.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    expect(world.refreshDisplays).toHaveBeenCalledTimes(1);
  });
});
