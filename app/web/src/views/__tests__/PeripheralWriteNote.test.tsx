import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { PeripheralsView } from "@/views/PeripheralsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";

// #736: the "Settings on the mouse · written just now" note stands at the head after Apply,
// and any read of that device replaces it. A pad that moves receiver -> Bluetooth -> receiver
// must not bring the old note back as if it were current.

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
// The shared keys and links ask next for the router.
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, prefetch: () => {} }),
  usePathname: () => "/peripherals/",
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

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
});

async function tick(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

const RECEIVER = { name: "Attack Shark X6", location: "hid:1" };
const BLUETOOTH = { name: "Attack Shark X6", location: "ble:1" };

function row(info: typeof RECEIVER) {
  return { id: "x6:note", ...info, vendor: "Attack Shark", kind: "mouse", adapter: "attack-shark-x6", serial: "", connected: true };
}

function detail(info: typeof RECEIVER): PeripheralDetail {
  return {
    info: {
      id: "x6:note",
      ...info,
      vendor: "Attack Shark",
      kind: "mouse",
      adapter: "attack-shark-x6",
      serial: "",
      connected: true,
    },
    schema: {
      device: "x6:note",
      kind: "mouse",
      sections: [
        {
          id: "lighting",
          title: "Lighting",
          properties: [{ key: "led-on", label: "LED on", kind: { type: "bool", default: false } }],
        },
      ],
      read_only: [],
      unreported: [],
    },
    values: { "led-on": { type: "bool", value: false } },
    access: { reads: true, writes: true },
    problem: null,
    read_at_ms: 1_700_000_000_000,
  } as unknown as PeripheralDetail;
}

// The live-data beat the page uses for its list (LIST_POLL_MS).
const LIST_POLL_MS = 10_000;

describe("the write note at the head", () => {
  it("goes for good once a read lands, even after a connection round trip", async () => {
    vi.useFakeTimers();
    api.peripherals.mockResolvedValue({ peripherals: [row(RECEIVER)] });
    api.peripheral.mockResolvedValue(detail(RECEIVER));
    api.patchPeripheral.mockResolvedValue({ ok: true });
    render(
      <>
        <StripSlotsProvider>
          <header>
            <StripSlot kind="title" />
            <StripSlot kind="actions" />
          </header>
          <PeripheralsView />
        </StripSlotsProvider>
      </>,
    );
    await tick(50);

    // One edit, applied: the note says the settings are on the mouse.
    fireEvent.click(screen.getByRole("switch", { name: "LED on" }));
    await tick(50);
    fireEvent.click(screen.getByRole("button", { name: "Apply" }));
    await tick(50);
    expect(screen.queryByText("Settings on the mouse · written just now")).not.toBeNull();

    // The pad moves to Bluetooth: the list poll sees it and a read lands.
    api.peripherals.mockResolvedValue({ peripherals: [row(BLUETOOTH)] });
    api.peripheral.mockResolvedValue(detail(BLUETOOTH));
    await tick(LIST_POLL_MS + 50);

    // Back on the receiver: a read landed in between, so the old note is not current again.
    api.peripherals.mockResolvedValue({ peripherals: [row(RECEIVER)] });
    api.peripheral.mockResolvedValue(detail(RECEIVER));
    await tick(LIST_POLL_MS + 50);
    expect(screen.queryByText(/written just now/)).toBeNull();
  });
});
