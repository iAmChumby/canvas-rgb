import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// #473, the displays' half: Save names the saved config's revision, and a stale 409 says
// another window changed it. A display with nothing saved sends no revision at all.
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

import { DisplaysView } from "@/views/DisplaysView";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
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
  headers: [],
  temps: [{ source: { type: "cpu" }, label: "CPU", celsius: 50 }],
  active_profile: "Default",
  profiles: ["Default"],
  floor_percent: 0,
  hot: [],
  chip_checked: false,
  gpu_fans_without_board: false,
};

function display(saved: boolean, rev?: number): DisplayStatus {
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
      source: { kind: "cpu_temp" },
      unit: "celsius",
      decimals: 1,
      blink_above: null,
      ...(rev === undefined ? {} : { rev }),
    },
    shown: null,
    saved,
  };
}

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

describe("a display saved over another window's save (#473)", () => {
  it("names the saved config's revision, then says another window changed it", async () => {
    const put = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "this display was changed in another window", undefined, undefined, {
          error: "stale",
          message: "this display was changed in another window",
          current: { ...display(true, 3).config },
        }),
      );
    (api as unknown as Record<string, unknown>).putDisplay = put;
    page([display(true, 2)]);

    fireEvent.click(screen.getByRole("checkbox", { name: /blinks/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(put.mock.calls[0]?.[0]).toBe("disp:one");
    expect(put.mock.calls[0]?.[2]).toBe(2);
    await waitFor(() => expect(screen.getAllByText(new RegExp(CONFLICT_MESSAGE)).length).toBeGreaterThan(0));
    await waitFor(() => expect(world.refreshDisplays).toHaveBeenCalled());
  });

  it("keeps the edit and the message when the other window's config comes in, and a second Save goes through", async () => {
    const theirs = display(true, 3);
    const put = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "changed", undefined, undefined, {
          error: "stale",
          message: "changed",
          current: { ...theirs.config, decimals: 0 },
        }),
      )
      .mockResolvedValue(theirs.config);
    (api as unknown as Record<string, unknown>).putDisplay = put;
    const view = page([display(true, 2)]);
    // The read after the refusal brings what the other window saved, as the real store does.
    world.refreshDisplays.mockImplementationOnce(async () => {
      world.state = { ...world.state, displays: [{ ...theirs, config: { ...theirs.config, decimals: 0 } }] };
      view.rerender(<DisplaysView />);
    });

    fireEvent.click(screen.getByRole("checkbox", { name: /blinks/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.getAllByText(new RegExp(CONFLICT_MESSAGE)).length).toBeGreaterThan(0));

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(2));
    expect(put.mock.calls[1]?.[1].blink_above).toBe(60);
    expect(put.mock.calls[1]?.[2]).toBe(3);
  });

  it("sends no revision for a display with nothing saved yet", async () => {
    const put = vi.fn().mockResolvedValue(display(true, 1).config);
    (api as unknown as Record<string, unknown>).putDisplay = put;
    page([display(false)]);

    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(put.mock.calls[0]?.[2]).toBeUndefined();
  });
});
