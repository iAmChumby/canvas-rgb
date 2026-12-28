import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SetupChecklist } from "@/views/setup/SetupChecklist";
import { patchSnap } from "@/lib/store";
import type { FansStatus } from "@/proto/FansStatus";
import type { Status } from "@/proto/Status";

const { api } = vi.hoisted(() => ({
  api: {
    completeOnboarding: vi.fn(async () => ({})),
    unknownDevices: vi.fn(async () => ({ devices: [], other: [] })),
    hardware: vi.fn(async () => ({
      board: "PRO B850-P WIFI (MS-7E56)",
      rows: [
        {
          kind: "fans" as const,
          name: "PRO B850-P WIFI (MS-7E56)",
          state: "works" as const,
          can: "Speeds shown and fans can be controlled.",
        },
      ],
    })),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

const baseFans: FansStatus = {
  chip: "NCT6687D-R @ 0xA20",
  hardware_watchdog: true,
  headers: [
    {
      id: "cpu_fan",
      label: "CPU Fan",
      rpm: 950,
      pwm_percent: 45,
      mode: { mode: "bios" },
      on_bios: true,
      override_reason: null,
      available: true,
      override_available: null,
    },
  ],
  temps: [{ source: { type: "cpu" }, label: "CPU", celsius: 45 }],
  active_profile: "Default",
  profiles: ["Default"],
  floor_percent: 20,
  hot: [],
  chip_problem: null,
  chip_checked: true,
  gpu_fans_without_board: false,
  read_only: false,
};

function makeStatus(effects: string[]): Status {
  return {
    version: "0.26.0",
    power: "running",
    brightness: 100,
    fps_target: 30,
    fps_measured: 30,
    frame_time_ms: 2,
    frames_rendered: 100,
    parked: false,
    devices_connected: 2,
    devices_total: 2,
    preview_subscribers: 0,
    active_scene: { id: "gaming", name: "Gaming" },
    active_effects: effects,
    openrgb: "connected",
    service: "connected",
    service_down_ms: null,
    conflicts: [],
    show_zone_panel: false,
    onboarding_complete: false,
    faults: [],
  };
}

beforeEach(() => {
  api.hardware.mockClear();
});

afterEach(() => {
  cleanup();
});

describe("SetupChecklist FoundHardware (#1186)", () => {
  it("stays hidden until setup reads Set up.", async () => {
    patchSnap({ status: makeStatus(["aurora"]), fans: baseFans, fansError: null, effects: [] });
    render(<SetupChecklist />);
    expect(screen.queryByRole("heading", { name: "Set up." })).toBeNull();
    expect(screen.queryByTestId("found-hardware")).toBeNull();
  });

  it("shows What canvas-rgb found once setup reads Set up.", async () => {
    patchSnap({ status: makeStatus(["spiral"]), fans: baseFans, fansError: null, effects: [] });
    render(<SetupChecklist />);
    expect(screen.getByRole("heading", { name: "Set up." })).toBeTruthy();
    expect(await screen.findByText("What canvas-rgb found")).toBeTruthy();
    expect(await screen.findByText("Speeds shown and fans can be controlled.")).toBeTruthy();
  });
});
