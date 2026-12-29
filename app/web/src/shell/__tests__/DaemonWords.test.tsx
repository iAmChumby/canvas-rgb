import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DaemonDown } from "@/components/DaemonDown";
import { StandingNotices } from "@/shell/GlobalBanners";
import { patchSnap } from "@/lib/store";
import type { Status } from "@/proto/Status";

// The pages say canvas-rgb, not "the daemon": the word is jargon to the person reading it.
// The status strip's own chrome keeps its words (lib/status.ts), and this is not about it.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/",
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  cleanup();
});

const status: Status = {
  version: "0.2.0",
  power: "running",
  brightness: 100,
  fps_target: 30,
  fps_measured: 30,
  frame_time_ms: 33.3,
  frames_rendered: 0,
  parked: false,
  devices_connected: 3,
  devices_total: 4,
  preview_subscribers: 0,
  active_effects: [],
  openrgb: "connected",
  service: "down",
  service_down_ms: 14000,
  conflicts: [],
  show_zone_panel: false,
  onboarding_complete: true,
  faults: [],
};

describe("the words on the page", () => {
  it("says canvas-rgb, not the daemon, when canvas-rgb is not answering", () => {
    const { container } = render(<DaemonDown onRetry={async () => undefined} />);
    // The whole page, not only the heading: the line under it is what a person reads next.
    const page = container.textContent ?? "";
    expect(page).toMatch(/canvas-rgb/);
    expect(page).not.toMatch(/daemon/i);
    // #730: the lead names what stopped in plain words, with no loopback address.
    expect(page).toContain("Its background service may still be starting, or it may have stopped.");
    expect(page).not.toMatch(/canvas-rgb's background service is not answering/);
    expect(page).not.toContain("127.0.0.1");
  });

  it("gives the SignalRGB notice the step and the key (#735)", () => {
    patchSnap({
      status: { ...status, service: "connected", service_down_ms: null, conflicts: [{ kind: "signal_rgb", process: true, service: false }] } as Status,
    });
    render(<StandingNotices />);
    const banner = screen.getByText(/Quit SignalRGB from its tray icon/);
    expect(banner.textContent).toContain("SignalRgb.exe");
    expect(screen.getByRole("button", { name: "Check again" })).toBeTruthy();
  });

  it("tells the person to stop SignalRgb.Service in Windows Services when only the service runs (#927)", () => {
    patchSnap({
      status: { ...status, service: "connected", service_down_ms: null, conflicts: [{ kind: "signal_rgb", process: false, service: true }] } as Status,
    });
    render(<StandingNotices />);
    const banner = screen.getByText(/SignalRgb\.Service/);
    expect(banner.textContent).toContain("Windows Services");
    expect(banner.textContent).not.toMatch(/tray icon|icon by the clock/i);
  });

  it("gives both steps when both SignalRgb.exe and SignalRgb.Service run (#927)", () => {
    patchSnap({
      status: { ...status, service: "connected", service_down_ms: null, conflicts: [{ kind: "signal_rgb", process: true, service: true }] } as Status,
    });
    render(<StandingNotices />);
    const banner = screen.getByText(/SignalRgb\.exe and SignalRgb\.Service/);
    expect(banner.textContent).toContain("tray icon");
    expect(banner.textContent).toContain("Windows Services");
  });

  it("says canvas-rgb, not the daemon, when the fan service is away", () => {
    patchSnap({ status });
    render(<StandingNotices />);
    const banner = screen.getByText(/has not heard from the fan service/);
    expect(banner.textContent ?? "").not.toMatch(/daemon/i);
    expect(banner.textContent ?? "").toMatch(/canvas-rgb/);
  });
});
