import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { UntestedDriverBlock } from "@/views/devices/UntestedDriversBlock";
import { DevicesView } from "@/views/DevicesView";
import { api } from "@/lib/endpoints";
import { patchSnap } from "@/lib/store";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { UntestedDriverInfo } from "@/proto/UntestedDriverInfo";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, prefetch: () => {} }),
  usePathname: () => "/devices/",
}));

vi.mock("@/lib/endpoints", () => ({
  api: {
    drivers: vi.fn(),
    setDriver: vi.fn(),
    getWhiteBalance: vi.fn(),
  },
}));

const base: UntestedDriverInfo = {
  id: "example-kb",
  name: "Example Keyboard",
  vendor: "ExampleCorp",
  vid: 0xcafe,
  pid: 0x1234,
  release: 0x0200,
  on: false,
  waiting: false,
  changed_from_release: null,
  tested: false,
  blocked_reason: null,
  last_error: null,
};

const sampleDevice: DeviceInfo = {
  id: "openrgb:strip-1",
  name: "Desk Strip",
  vendor: "Acme",
  kind: "led_strip",
  adapter: "openrgb",
  adapter_index: 0,
  serial: "s1",
  location: "HID: 0x01",
  connected: true,
  zones: [{ index: 0, name: "Strip", kind: { type: "linear" }, led_count: 10, min_leds: 10, max_leds: 10, resizable: false }],
};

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
});

beforeEach(() => {
  vi.mocked(api.drivers).mockResolvedValue({ drivers: [] });
  vi.mocked(api.setDriver).mockResolvedValue({ ...base, on: true });
  vi.mocked(api.getWhiteBalance).mockResolvedValue({ devices: {} });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null, lights: null, chains: null, status: null });
});

describe("UntestedDriverBlock (#1168)", () => {
  it("shows no untested driver panel on Devices when the driver list is empty", async () => {
    patchSnap({
      devices: [sampleDevice],
      devicesTotal: 1,
      devicesError: null,
      lights: [],
      chains: [],
      status: null,
      statusError: null,
    });
    render(<DevicesView />);
    await screen.findByTestId("device-card");
    await act(async () => {});
    expect(api.drivers).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("untested-driver-block")).toBeNull();
  });

  it("shows plain untested notice and Try it button when off", () => {
    render(<UntestedDriverBlock driver={base} onChanged={vi.fn()} />);
    expect(screen.getByText(/Nobody has tested this yet/i)).toBeTruthy();
    expect(screen.getByText(/forgotten when you unplug/i)).toBeTruthy();
    expect(screen.getByText(/Close the maker's app first/i)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try it: Example Keyboard" })).toBeTruthy();
  });

  it("calls setDriver(true) when Try it is clicked", async () => {
    const onChanged = vi.fn();
    render(<UntestedDriverBlock driver={base} onChanged={onChanged} />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Try it: Example Keyboard" }));
    });
    expect(api.setDriver).toHaveBeenCalledWith("example-kb", true);
    expect(onChanged).toHaveBeenCalledWith({ ...base, on: true });
  });

  it("shows Turn off when on and explains firmware update when release changed", () => {
    const { rerender } = render(
      <UntestedDriverBlock driver={{ ...base, on: true }} onChanged={vi.fn()} />,
    );
    expect(screen.getByRole("button", { name: "Turn off Example Keyboard" })).toBeTruthy();

    rerender(
      <UntestedDriverBlock driver={{ ...base, changed_from_release: 0x0100 }} onChanged={vi.fn()} />,
    );
    expect(screen.getByText(/firmware updated/i)).toBeTruthy();
    expect(screen.getByText(/0x0100/)).toBeTruthy();
    expect(screen.getByText(/0x0200/)).toBeTruthy();
  });

  it("disables Try it and shows the conflict reason when blocked", () => {
    render(
      <UntestedDriverBlock
        driver={{ ...base, blocked_reason: "OpenRGB also lists an ExampleCorp device." }}
        onChanged={vi.fn()}
      />,
    );
    expect(screen.getByText("OpenRGB also lists an ExampleCorp device.")).toBeTruthy();
    const btn = screen.getByRole("button", { name: "Try it: Example Keyboard" }) as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
  });

  it("offers Turn off while the driver waits for its device to come back", async () => {
    const off = { ...base };
    vi.mocked(api.setDriver).mockResolvedValue(off);
    const onChanged = vi.fn();
    render(
      <UntestedDriverBlock
        driver={{ ...base, waiting: true, blocked_reason: "Example Keyboard is unplugged." }}
        onChanged={onChanged}
      />,
    );
    expect(screen.getByText("Waiting")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try it: Example Keyboard" })).toBeNull();
    await act(async () => {
      screen.getByRole("button", { name: "Turn off Example Keyboard" }).click();
    });
    expect(api.setDriver).toHaveBeenCalledWith("example-kb", false);
    expect(onChanged).toHaveBeenCalledWith(off);
  });

  it("shows last_error through ErrorState", () => {
    render(
      <UntestedDriverBlock
        driver={{
          ...base,
          last_error: "Blocked an unexpected feature report for example-kb (report 0x00, 9 bytes); nothing was sent.",
        }}
        onChanged={vi.fn()}
      />,
    );
    expect(screen.getByText(/Blocked an unexpected feature report/i)).toBeTruthy();
    expect(screen.getByText(/nothing was sent/i)).toBeTruthy();
  });
});
