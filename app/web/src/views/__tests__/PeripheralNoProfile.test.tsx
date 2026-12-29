import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { PeripheralsView } from "@/views/PeripheralsView";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";

// #1089: a pad with no saved profile has no settings, and a person who saves one in 8BitDo's app
// must be able to find it with Read again.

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

const WHY =
  "This controller has no saved profile for the mode it is in (XInput), so there are no settings to show and its ring lights cannot be set.";

const info = {
  id: "eightbitdo-ultimate-2:2dc8",
  name: "8BitDo Ultimate 2 Wireless (XInput)",
  vendor: "8BitDo",
  kind: "game_controller",
  adapter: "eightbitdo-ultimate-2",
  serial: "",
  location: "hid:2dc8:310b",
  connected: true,
  settings_rev: 0,
};

const blank = {
  info,
  schema: { device: info.id, kind: "game_controller", sections: [], read_only: [], unreported: [] },
  values: {},
  access: { reads: true, writes: true },
  problem: WHY,
} as unknown as PeripheralDetail;

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
  api.peripherals.mockResolvedValue({ peripherals: [info] });
  api.peripheral.mockResolvedValue(blank);
});

describe("a controller with no saved profile", () => {
  it("says why where the settings would be, without connection advice", async () => {
    render(<PeripheralsView />);
    expect(await screen.findAllByText(WHY)).toHaveLength(1);
    expect(screen.queryByText(/over this connection/)).toBeNull();
    expect(screen.queryByText(/XInput mode/)).toBeNull();
    expect(screen.getByText(/Save a profile for this mode in 8BitDo/)).toBeTruthy();
    const change = screen.getByRole("switch", { name: "Change settings on this peripheral" }) as HTMLButtonElement;
    expect(change.disabled).toBe(true);
  });

  it("asks the pad again on Read again", async () => {
    render(<PeripheralsView />);
    await screen.findByText(WHY);
    const again = screen.getByRole("button", { name: "Read again" }) as HTMLButtonElement;
    expect(again.disabled).toBe(false);
    fireEvent.click(again);
    await waitFor(() => expect(api.peripheral).toHaveBeenCalledWith(info.id, { fresh: true }));
  });
});
