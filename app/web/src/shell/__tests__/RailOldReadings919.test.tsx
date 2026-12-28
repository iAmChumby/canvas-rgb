import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { patchSnap } from "@/lib/store";
import { links } from "@/lib/status";
import { useRailData } from "@/shell/RailData";
import { RailDeck } from "@/shell/RailDeck";
import type { Status } from "@/proto/Status";

// #919 A-058/A-265: when the background service stops answering, the rail must not keep
// showing the last readings as if they were current, and the status details must say it
// is not answering instead of "connecting". One missed poll keeps the last status in the
// store (store.ts drops it on the second failure), so values hold through a single miss.

const peripherals = vi.hoisted(() => ({ count: 3 as number | null }));

vi.mock("@/shell/peripheralCount", () => ({
  usePeripheralCount: () => peripherals.count,
}));

vi.mock("@/shell/RailStrip", () => ({
  RailStrip: () => null,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function status(over: Partial<Status> = {}): Status {
  return {
    version: "0.24.0",
    power: "running",
    brightness: 80,
    fps_target: 30,
    fps_measured: 30,
    frame_time_ms: 33.3,
    frames_rendered: 10,
    parked: false,
    devices_connected: 2,
    devices_total: 3,
    preview_subscribers: 0,
    active_effects: ["rain"],
    active_scene: { id: "s", name: "Purple Rain" },
    openrgb: "connected",
    service: "connected",
    service_down_ms: null,
    conflicts: [],
    show_zone_panel: false,
    onboarding_complete: true,
    faults: [],
    ...over,
  } as unknown as Status;
}

function answered() {
  patchSnap({
    status: status(),
    statusError: null,
    statusFault: null,
    effects: [{ id: "rain", name: "Rain" }] as never,
    devices: [{ id: "d1", connected: true }, { id: "d2", connected: true }, { id: "d3", connected: false }] as never,
    devicesTotal: 3,
    displays: [{ id: "m1" }, { id: "m2" }] as never,
    scenes: { active: "s", scenes: [{ id: "s", name: "Purple Rain", rev: 1, groups: [] }], group_states: [] } as never,
    fans: {
      headers: [{ id: "cpu_fan", rpm: 900, on_bios: false }],
      temps: [
        { source: { type: "cpu" }, celsius: 54 },
        { source: { type: "gpu" }, celsius: 61 },
      ],
      active_profile: "Quiet",
    } as never,
  });
}

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

beforeEach(() => {
  peripherals.count = 3;
  answered();
});

afterEach(() => cleanup());

describe("the rail after the service stops answering (#919 A-058)", () => {
  it("holds the last values through one missed poll", () => {
    const { result } = renderHook(() => useRailData());
    expect(result.current.devices).toEqual({ connected: 2, total: 3 });
    expect(result.current.fans).toBe("Quiet");
    // One failed read: the store keeps the last status and sets the error (#919 flicker rule).
    act(() => patchSnap({ statusError: "canvas-rgb did not answer", statusFault: "down" }));
    expect(result.current.devices).toEqual({ connected: 2, total: 3 });
    expect(result.current.displays).toBe(2);
    expect(result.current.peripherals).toBe(3);
    expect(result.current.fans).toBe("Quiet");
    expect(result.current.scene).toBe("Purple Rain");
  });

  it("shows no reading as current once the service has stopped answering", () => {
    const { result } = renderHook(() => useRailData());
    expect(result.current.devices).not.toBeNull();
    // The second failed read drops the status: this is the store's settled "no answer".
    act(() => patchSnap({ status: null, statusError: "canvas-rgb did not answer", statusFault: "down" }));
    expect(result.current.scene).toBeNull();
    expect(result.current.effect).toBeNull();
    expect(result.current.devices).toBeNull();
    expect(result.current.displays).toBeNull();
    expect(result.current.peripherals).toBeNull();
    expect(result.current.fans).toBeNull();
    expect(result.current.paused).toBe(false);
  });

  it("fills again without a reload when the service answers again", () => {
    const { result } = renderHook(() => useRailData());
    act(() => patchSnap({ status: null, statusError: "canvas-rgb did not answer", statusFault: "down" }));
    expect(result.current.devices).toBeNull();
    act(() => patchSnap({ status: status(), statusError: null, statusFault: null }));
    expect(result.current.devices).toEqual({ connected: 2, total: 3 });
    expect(result.current.displays).toBe(2);
    expect(result.current.peripherals).toBe(3);
    expect(result.current.fans).toBe("Quiet");
    expect(result.current.scene).toBe("Purple Rain");
  });

  it("blanks the System tab meters once the service has stopped answering", () => {
    render(<RailDeck />);
    fireEvent.click(screen.getByRole("radio", { name: "System" }));
    const values = () =>
      Array.from(document.querySelectorAll(".rail-meter-value")).map((el) => el.textContent);
    expect(values()[0]).toContain("54");
    // One missed poll: meters hold.
    act(() => patchSnap({ statusError: "canvas-rgb did not answer", statusFault: "down" }));
    expect(values()[0]).toContain("54");
    // Settled no-answer: every meter is a dash, none carries the old reading.
    act(() => patchSnap({ status: null, statusError: "canvas-rgb did not answer", statusFault: "down" }));
    for (const v of values()) expect(v).toContain("—");
    expect(document.body.textContent).not.toContain("54");
    // Back again: the readings fill without a reload.
    act(() => patchSnap({ status: status(), statusError: null, statusFault: null }));
    expect(values()[0]).toContain("54");
  });

  it("shows a dash on the Fans meter while the fan test is in a judging phase (#1146)", () => {
    render(<RailDeck />);
    fireEvent.click(screen.getByRole("radio", { name: "System" }));
    const fanMeter = () =>
      Array.from(document.querySelectorAll(".rail-meter-value"))[2]?.textContent ?? "";
    expect(fanMeter()).toContain("900");

    for (const phase of ["spinning", "restoring", "asking"] as const) {
      act(() =>
        patchSnap({
          fans: {
            headers: [{ id: "cpu_fan", rpm: 900, on_bios: false }],
            temps: [
              { source: { type: "cpu" }, celsius: 54 },
              { source: { type: "gpu" }, celsius: 61 },
            ],
            active_profile: "Quiet",
            test: { phase, step: 2, steps: 8, message: null, results: [] },
          } as never,
        }),
      );
      expect(fanMeter(), phase).toContain("—");
      expect(fanMeter(), phase).not.toContain("900");
    }

    for (const phase of ["ready", "measuring", "done", "stopped"] as const) {
      act(() =>
        patchSnap({
          fans: {
            headers: [{ id: "cpu_fan", rpm: 900, on_bios: false }],
            temps: [
              { source: { type: "cpu" }, celsius: 54 },
              { source: { type: "gpu" }, celsius: 61 },
            ],
            active_profile: "Quiet",
            test: { phase, step: 2, steps: 8, message: null, results: [] },
          } as never,
        }),
      );
      expect(fanMeter(), phase).toContain("900");
    }
  });
});

describe("the status details after the service stops (#919 A-265)", () => {
  it("says not answering, never connecting, for the links behind the service", () => {
    const all = links(null, "down");
    for (const l of all) expect(l.state).not.toBe("connecting");
    expect(all[1]?.state).toContain("not answering");
    expect(all[2]?.state).toContain("not answering");
  });

  it("still says connecting while the service has simply not answered yet", () => {
    const all = links(null, null);
    expect(all[0]?.state).toBe("connecting");
    expect(all[1]?.state).toBe("connecting");
  });

  it("keeps the daemon's own words when it answered", () => {
    const all = links(status({ openrgb: "down", service: "connecting" }), null);
    expect(all[1]?.state).toBe("down");
    expect(all[2]?.state).toBe("connecting");
  });
});
