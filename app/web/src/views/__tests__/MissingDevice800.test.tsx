import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { CommandPalette } from "@/components/CommandPalette";
import { DeviceChecklist } from "@/components/DeviceChecklist";
import { api } from "@/lib/endpoints";
import * as host from "@/lib/host";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshDevices } from "@/lib/store";
import { missingDeviceCommand } from "@/shell/commands";
import { DevicesView } from "@/views/DevicesView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// #800: a person whose device is not there can get from the list and from search to the
// checklist, and the checklist gives them something to do about it.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {} }),
  usePathname: () => "/devices/",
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
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null });
});

const WHY = "Why isn't my device here?";

describe("the way to the checklist", () => {
  it("stands in the top bar of a device list that has devices", async () => {
    window.history.replaceState({}, "", "/devices/");
    await act(async () => {
      await refreshDevices();
    });
    render(
      <StripSlotsProvider>
        <StripSlot kind="actions" />
        <DevicesView />
      </StripSlotsProvider>,
    );
    const cards = await screen.findAllByTestId("device-card");
    const key = await screen.findByRole("link", { name: WHY });
    expect(key.getAttribute("href")).toMatch(/^\/help\/?#checklist$/);
    expect(cards[0]!.compareDocumentPosition(key) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
  });

  it.each(["missing", "not showing", "detect"])("is found in the palette by %j", (query) => {
    const run = vi.fn();
    const other = { id: "x", group: "Pages", label: "Go to Devices", run: () => {} };
    render(<CommandPalette commands={[other, missingDeviceCommand(run)]} onClose={() => {}} />);
    fireEvent.change(screen.getByRole("combobox"), { target: { value: query } });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual([WHY]);
    fireEvent.click(screen.getByRole("option", { name: WHY }));
    expect(run).toHaveBeenCalled();
  });
});

describe("the checklist's next step for a device OpenRGB does not list", () => {
  it("rescans, and says so when the rescan fails", async () => {
    const rescan = vi
      .spyOn(api, "rescanDevices")
      .mockRejectedValue(new ApiFailure(503, "service_unavailable", "OpenRGB did not answer in time"));
    render(<DeviceChecklist />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Rescan devices" }));
    });
    expect(rescan).toHaveBeenCalled();
    expect(await screen.findByText(/Rescan failed: OpenRGB did not answer in time/)).toBeTruthy();
  });

  it("says what each rescan found, also twice in one minute with nothing new", async () => {
    vi.spyOn(api, "rescanDevices").mockResolvedValue({ devices: [] });
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      render(<DeviceChecklist />);
      const press = async (second: number) => {
        vi.setSystemTime(new Date(2026, 11, 23, 10, 30, second));
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Rescan devices" }));
        });
        return screen.getByText(/^0 connected at /).textContent;
      };
      expect(await press(5)).not.toBe(await press(9));
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    ["OpenRGB's device list", "https://openrgb.org/devices.html"],
    ["Device support template", "device_support.yml"],
  ])("opens %s outside the editor", (name, address) => {
    const open = vi.spyOn(host, "openExternal").mockResolvedValue();
    render(<DeviceChecklist />);
    fireEvent.click(screen.getByRole("link", { name }));
    expect(open).toHaveBeenCalledWith(expect.stringContaining(address));
  });
});
