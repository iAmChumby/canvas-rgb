import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { patchSnap } from "@/lib/store";
import { HelloStep } from "@/views/editor/HelloStep";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { Status } from "@/proto/Status";

// The first screen reads two requests: the status and the list of devices. It may only say
// "no lights" once the list has answered, and it names the list when that read itself failed
// (#734). It also counts the app's one noun, devices (#731), and words the SignalRGB card from
// the two flags the service reports (#750), with the check-again key saying what it found (#739).

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  patchSnap({ devices: null, devicesTotal: null, devicesError: null, status: null });
});

const stick = (id: string, connected = true): DeviceInfo => ({
  id: `openrgb:${id}`,
  name: id,
  vendor: "fake",
  kind: "dram",
  adapter: "openrgb",
  adapter_index: 0,
  serial: id,
  location: "smbus",
  connected,
  zones: [],
});

const status = (over: Record<string, unknown> = {}): Status =>
  ({ openrgb: "connected", conflicts: [], ...over }) as unknown as Status;

const draw = () => render(<HelloStep onStart={() => {}} onLater={() => {}} play={async () => {}} />);

describe("the first screen before the list of devices has answered", () => {
  it("waits instead of saying no lights when the list has not arrived", () => {
    patchSnap({ status: status(), devices: null, devicesError: null });
    draw();

    expect(screen.getByText("Finding your lights")).toBeTruthy();
    expect(screen.queryByText("No lights found.")).toBeNull();
    expect(screen.queryByText("Try these, top to bottom.")).toBeNull();
  });

  it("names the list, not the hardware, when the list's own read failed", () => {
    patchSnap({ status: status(), devices: null, devicesError: "the request failed" });
    draw();

    expect(screen.getByText("canvas-rgb could not read the list of lights.")).toBeTruthy();
    expect(screen.queryByText("No lights found.")).toBeNull();
  });

  it("says no lights once the list has answered with none", () => {
    patchSnap({ status: status(), devices: [], devicesError: null });
    draw();

    expect(screen.getByText("No lights found.")).toBeTruthy();
  });

  it("counts devices, the app's one noun", () => {
    patchSnap({ status: status(), devices: [stick("one"), stick("two"), stick("gone", false)], devicesError: null });
    draw();

    expect(screen.getByText("devices found")).toBeTruthy();
  });
});

describe("the SignalRGB card", () => {
  const conflict = (process: boolean, service: boolean) =>
    status({ conflicts: [{ kind: "signal_rgb", process, service }] });

  it("sends a process-only conflict to the tray icon", () => {
    patchSnap({ status: conflict(true, false), devices: [] });
    draw();
    expect(screen.getByText("Quit SignalRGB from its tray icon.")).toBeTruthy();
  });

  it("names the service, which has no tray icon, when only the service runs", () => {
    patchSnap({ status: conflict(false, true), devices: [] });
    draw();
    expect(screen.getByText(/SignalRGB's background service is still running/)).toBeTruthy();
    expect(screen.getByText(/Stop SignalRgb\.Service in Windows Services/)).toBeTruthy();
    expect(screen.queryByText("Quit SignalRGB from its tray icon.")).toBeNull();
  });

  it("names both when both run", () => {
    patchSnap({ status: conflict(true, true), devices: [] });
    draw();
    expect(screen.getByText(/Quit SignalRGB from its tray icon, and stop SignalRgb\.Service/)).toBeTruthy();
  });

  it("says the check found it still running, instead of doing nothing visibly", async () => {
    const still = conflict(true, false);
    vi.spyOn(api, "status").mockResolvedValue(still);
    patchSnap({ status: still, devices: [] });
    draw();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    });

    expect(await screen.findByText("SignalRGB is still running.")).toBeTruthy();
  });

  it("shows an error instead of saying SignalRGB is still running when the check fails", async () => {
    const still = conflict(true, false);
    vi.spyOn(api, "status").mockRejectedValue(new Error("service unreachable"));
    patchSnap({ status: still, devices: [] });
    draw();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    });

    expect(screen.queryByText("SignalRGB is still running.")).toBeNull();
    expect(await screen.findByText(/Could not check whether SignalRGB is still running/)).toBeTruthy();
  });
});
