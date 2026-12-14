import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { links, problems } from "@/lib/status";
import { pageTitleFor, ShellLoadingFrame } from "@/shell/Shell";
import type { Status } from "@/proto/Status";

// B22 audit fixes on the shell's own words and first frame (#730, #731, #734, #741, #749).

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/",
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => cleanup());

function status(over: Partial<Status> = {}): Status {
  return {
    version: "0.20.0",
    power: "running",
    brightness: 100,
    fps_target: 30,
    fps_measured: 30,
    frame_time_ms: 33.3,
    frames_rendered: 0,
    parked: false,
    devices_connected: 13,
    devices_total: 13,
    preview_subscribers: 0,
    active_effects: [],
    active_scene: null,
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

describe("the background service's name (#730)", () => {
  it("names the link for what it is, with no daemon word anywhere", () => {
    const all = links(status(), null);
    expect(all[0]?.name).toBe("Background service");
    expect(problems(null, "down")[0]?.text).toBe("Background service not running");
    expect(problems(null, null)[0]?.text).toBe("Background service starting");
    for (const l of all) expect(l.name).not.toMatch(/daemon/i);
  });

  it("keeps one fixed word for the engine fault (#731)", () => {
    expect(problems(null, "engine")[0]?.text).toBe("Engine not answering");
  });
});

describe("a device away is a problem of the mark (#741)", () => {
  it("counts the away devices in the fault list", () => {
    const list = problems(status({ devices_connected: 12, devices_total: 13 }), null);
    expect(list[0]?.text).toBe("1 device not connected");
    expect(list[0]?.tone).toBe("warn");
    expect(problems(status({ devices_connected: 11, devices_total: 13 }), null)[0]?.text).toBe(
      "2 devices not connected",
    );
    expect(problems(status(), null)).toEqual([]);
  });
});

describe("the window title names the page (#749)", () => {
  it("gives each route its own title in the heading's words", () => {
    expect(pageTitleFor("/")).toBe("Scenes — canvas-rgb");
    expect(pageTitleFor("/effects/")).toBe("Effects — canvas-rgb");
    expect(pageTitleFor("/devices/")).toBe("Devices — canvas-rgb");
    expect(pageTitleFor("/help/")).toBe("Help and About — canvas-rgb");
    expect(pageTitleFor("/updates/")).toBe("Updates — canvas-rgb");
    expect(pageTitleFor("/nope/")).toBeNull();
  });
});

describe("the first frame is shaped like the page (#734)", () => {
  it("draws the effects gallery's tiles while the first answer is in flight", () => {
    const { container } = render(<ShellLoadingFrame pathname="/effects/" />);
    expect(container.querySelector(".load-frame")).toBeTruthy();
    expect(container.querySelector(".effect-gallery")).toBeTruthy();
  });

  it("draws rows for a list page", () => {
    const { container } = render(<ShellLoadingFrame pathname="/devices/" />);
    expect(container.querySelector("[data-testid='device-card']")).toBeTruthy();
  });
});
