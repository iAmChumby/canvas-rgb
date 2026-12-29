import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { patchSnap } from "@/lib/store";
import { StatusStrip } from "@/shell/StatusStrip";
import { StripSlotsProvider } from "@/shell/PageHeader";
import type { Fault } from "@/proto/Fault";
import type { Status } from "@/proto/Status";

// #580 fix pass C1, C2: the count is not a summary that hides the first problem, and a dismissed
// fault says so in the mark and offers a way back.

const path = vi.hoisted(() => ({ current: "/" }));
const dismissFault = vi.fn(async (_key?: string) => undefined);
const showAgain = vi.fn(async (_key?: string) => undefined);
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => path.current,
}));
vi.mock("@/lib/endpoints", () => ({
  api: {
    patchOutput: vi.fn(async () => undefined),
    dismissFault: (key: string) => dismissFault(key),
    showFaultAgain: (key: string) => showAgain(key),
  },
}));
vi.mock("@/lib/store", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/store")>()),
  refreshStatus: vi.fn(async () => undefined),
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
});
afterEach(() => {
  cleanup();
  dismissFault.mockClear();
  showAgain.mockClear();
});

const fault = (key: string, dismissed = false): Fault => ({
  kind: "fan_chip",
  key,
  affected: `Fan note ${key}`,
  fix: "Install PawnIO.",
  dismissed,
});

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
    devices_connected: 0,
    devices_total: 0,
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

function openStrip() {
  patchSnap({ statusError: null, statusFault: null, effects: [], scenes: null, scenesError: null });
  return render(
    <StripSlotsProvider>
      <StatusStrip detailsOpen onDetailsOpen={() => undefined} />
    </StripSlotsProvider>,
  );
}

function mark(): HTMLElement {
  return document.querySelector(".strip-mark") as HTMLElement;
}

function problemText(): string {
  return document.querySelector(".strip-details-problems")?.textContent ?? "";
}

describe("the count lists every problem (C1)", () => {
  it("shows the one fault in the popover as well as the mark", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111")] }) });
    openStrip();
    expect(mark().textContent).toContain("1 warning");
    expect(problemText()).toContain("Fan note 1111111111111111");
  });

  it("lists both faults and still names the mark's count", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111"), fault("2222222222222222")] }) });
    openStrip();
    expect(mark().textContent).toContain("2 warnings");
    expect(problemText()).toContain("Fan note 1111111111111111");
    expect(problemText()).toContain("Fan note 2222222222222222");
  });

  it("keeps Safe start visible in the popover beside a fault", () => {
    patchSnap({
      status: status({ safe_start: { active: true, unclean_streak: 1 }, faults: [fault("1111111111111111")] }),
    });
    openStrip();
    expect(mark().textContent).toContain("1 warning");
    expect(problemText()).toContain("Safe start");
    expect(problemText()).toContain("Fan note 1111111111111111");
  });

  it("says a device is not connected instead of all-clear beside it (#741)", () => {
    patchSnap({
      status: status({ devices_connected: 12, devices_total: 13 }),
      devices: [{ id: "a", name: "Strip", connected: false, zones: [] }, { id: "b", name: "Stick", connected: true, zones: [] }] as never,
    });
    openStrip();
    expect(mark().textContent).toContain("1 device not connected");
    expect(mark().textContent).not.toContain("All links connected");
    expect(mark().getAttribute("data-tone")).toBe("warn");
    expect(problemText()).toContain("Strip");
  });

  it("makes the accessible name match the visible count", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111")] }) });
    openStrip();
    expect(mark().getAttribute("aria-label")).toBe(mark().textContent);
    expect(mark().getAttribute("data-tip")).toBe(mark().textContent);
  });
});

describe("a dismissed fault says so and can be shown again (C2)", () => {
  it("marks the count as dismissed and offers Show again", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)] }) });
    openStrip();
    expect(mark().textContent).toContain("1 warning, dismissed");
    expect(mark().getAttribute("aria-label")).toBe(mark().textContent);
    expect(screen.getByRole("button", { name: "Show again" })).toBeTruthy();
    screen.getByRole("button", { name: "Show again" }).click();
    expect(showAgain).toHaveBeenCalledWith("1111111111111111");
  });

  it("never reads All connected over an active dismissed fault", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)] }) });
    openStrip();
    expect(mark().textContent).not.toContain("All connected");
  });

  it("keeps the full words in the mark, with the count in the badge", () => {
    // #586 R4: the strip's own content box, not the window, decides whether the words are drawn.
    // The same full sentence is always in the DOM; CSS hides it when the strip's box is narrow and
    // the icon carries the short count.
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)] }) });
    openStrip();
    const m = mark();
    expect(m.textContent).toBe("1 warning, dismissed");
    expect(m.querySelector("[data-count='1']")).toBeTruthy();
    expect(m.getAttribute("aria-label")).toBe("1 warning, dismissed");
    expect(m.getAttribute("data-tip")).toBe("1 warning, dismissed");
    expect(m.getAttribute("data-dismissed")).toBe("true");
  });
});

describe("a dismissed note does not hide a live problem (#920 A-057)", () => {
  it("names the device that is not connected instead of the dismissed count", () => {
    patchSnap({
      status: status({ faults: [fault("1111111111111111", true)], devices_connected: 12, devices_total: 13 }),
      devices: [{ id: "a", name: "Strip", connected: false, zones: [] }, { id: "b", name: "Stick", connected: true, zones: [] }] as never,
    });
    openStrip();
    expect(mark().textContent).toBe("1 device not connected");
    expect(mark().getAttribute("data-tone")).toBe("warn");
    expect(mark().getAttribute("data-dismissed")).toBeNull();
    expect(mark().querySelector("[data-count]")).toBeNull();
    // The dismissed note is still in the popover, with its way back.
    expect(problemText()).toContain("Fan note 1111111111111111");
    expect(screen.getByRole("button", { name: "Show again" })).toBeTruthy();
  });

  it("names a red problem in words and color over a dismissed amber note", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)], service: "down" }) });
    openStrip();
    expect(mark().textContent).toBe("Fan control off");
    expect(mark().getAttribute("data-tone")).toBe("down");
    expect(mark().getAttribute("data-dismissed")).toBeNull();
  });

  it("takes the tone from a live red fault behind a dismissed amber one", () => {
    const red: Fault = { kind: "open_rgb_down", key: "2222222222222222", affected: "OpenRGB is not connected", fix: "Start OpenRGB.", dismissed: false };
    patchSnap({ status: status({ faults: [fault("1111111111111111", true), red] }) });
    openStrip();
    expect(mark().textContent).toBe("2 warnings");
    expect(mark().getAttribute("data-tone")).toBe("down");
  });

  it("keeps the count as it was when a new fault of the same kind is not dismissed", () => {
    patchSnap({ status: status({ faults: [fault("1111111111111111", true), fault("2222222222222222")] }) });
    openStrip();
    expect(mark().textContent).toContain("2 warnings");
    expect(mark().textContent).not.toContain("dismissed");
    expect(mark().getAttribute("data-tone")).toBe("warn");
  });
});

describe("a refused key in the strip (#798)", () => {
  it("says a refused pause under the key, with no toast, and a change of power clears it", async () => {
    vi.mocked(api.patchOutput).mockRejectedValueOnce(new Error("the daemon is busy"));
    patchSnap({ status: status() });
    render(<NotifyHost />);
    openStrip();
    fireEvent.click(screen.getByRole("button", { name: "Pause lights" }));
    const line = await screen.findByText("The lights were not paused: the daemon is busy");
    expect(line.closest(".strip-controls")).toBeTruthy();
    expect(line.closest("[role='alert']")?.textContent).toContain("Press the key again.");
    expect(document.querySelector(".notify-body")).toBeNull();
    act(() => patchSnap({ status: status({ power: "paused" }) }));
    expect(screen.queryByText(/The lights were not paused/)).toBeNull();
  });

  it("says a refused Show again inside the popover, with no toast", async () => {
    showAgain.mockRejectedValueOnce(new Error("the daemon is busy"));
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)] }) });
    render(<NotifyHost />);
    openStrip();
    fireEvent.click(screen.getByRole("button", { name: "Show again" }));
    const line = await screen.findByText("The note was not shown again: the daemon is busy");
    expect(line.closest(".strip-details")).toBeTruthy();
    expect(document.querySelector(".notify-body")).toBeNull();
  });
});

describe("a cleared Pause error stays cleared (#798)", () => {
  const LINE = "The lights were not paused: the daemon is busy";
  const failPause = async () => {
    vi.mocked(api.patchOutput).mockRejectedValueOnce(new Error("the daemon is busy"));
    fireEvent.click(screen.getByRole("button", { name: "Pause lights" }));
    await screen.findByText(LINE);
  };

  it("does not come back when the power or the page changes back", async () => {
    patchSnap({ status: status() });
    const view = openStrip();
    await failPause();
    act(() => patchSnap({ status: status({ power: "paused" }) }));
    act(() => patchSnap({ status: status() }));
    expect(screen.queryByText(LINE)).toBeNull();
    await failPause();
    const again = () =>
      view.rerender(
        <StripSlotsProvider>
          <StatusStrip detailsOpen onDetailsOpen={() => undefined} />
        </StripSlotsProvider>,
      );
    path.current = "/fans/";
    again();
    path.current = "/";
    again();
    expect(screen.queryByText(LINE)).toBeNull();
  });

  it.each([
    ["its close key", () => fireEvent.click(screen.getByRole("button", { name: "Dismiss" }))],
    ["Escape", () => fireEvent.keyDown(window, { key: "Escape" })],
    ["a press outside", () => fireEvent.pointerDown(document.body)],
  ])("goes on %s", async (_how, close) => {
    patchSnap({ status: status() });
    openStrip();
    await failPause();
    fireEvent.pointerDown(screen.getByText(LINE));
    expect(screen.getByText(LINE)).toBeTruthy();
    close();
    expect(screen.queryByText(LINE)).toBeNull();
  });

  it("does not show a popover error again when the popover is reopened", async () => {
    showAgain.mockRejectedValueOnce(new Error("the daemon is busy"));
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)] }) });
    const view = openStrip();
    const open = (detailsOpen: boolean) =>
      view.rerender(
        <StripSlotsProvider>
          <StatusStrip detailsOpen={detailsOpen} onDetailsOpen={() => undefined} />
        </StripSlotsProvider>,
      );
    fireEvent.click(screen.getByRole("button", { name: "Show again" }));
    await screen.findByText("The note was not shown again: the daemon is busy");
    open(false);
    open(true);
    expect(screen.queryByText(/The note was not shown again/)).toBeNull();
  });

  it("says a Show again that fails after the popover closed as a toast", async () => {
    let reject!: (e: Error) => void;
    showAgain.mockImplementationOnce(() => new Promise<undefined>((_r, no) => (reject = no)));
    patchSnap({ status: status({ faults: [fault("1111111111111111", true)] }) });
    render(<NotifyHost />);
    const view = openStrip();
    fireEvent.click(screen.getByRole("button", { name: "Show again" }));
    view.rerender(
      <StripSlotsProvider>
        <StatusStrip detailsOpen={false} onDetailsOpen={() => undefined} />
      </StripSlotsProvider>,
    );
    await act(async () => reject(new Error("the daemon is busy")));
    await waitFor(() =>
      expect(document.querySelector(".notify-body")?.textContent).toContain("The note was not shown again"),
    );
  });
});

// The leftovers of #798's last review.
describe("the refused Pause line (#798 follow-up)", () => {
  const LINE = "The lights were not paused: the daemon is busy";

  it("stays when an open list already took the Escape", async () => {
    vi.mocked(api.patchOutput).mockRejectedValueOnce(new Error("the daemon is busy"));
    patchSnap({ status: status() });
    openStrip();
    fireEvent.click(screen.getByRole("button", { name: "Pause lights" }));
    await screen.findByText(LINE);
    const escape = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    escape.preventDefault();
    act(() => void window.dispatchEvent(escape));
    expect(screen.getByText(LINE)).toBeTruthy();
  });

  it("names the key that was pressed when the power changed meanwhile", async () => {
    let reject!: (e: Error) => void;
    vi.mocked(api.patchOutput).mockImplementationOnce(() => new Promise<never>((_r, no) => (reject = no)));
    patchSnap({ status: status() });
    openStrip();
    fireEvent.click(screen.getByRole("button", { name: "Pause lights" }));
    act(() => patchSnap({ status: status({ power: "paused" }) }));
    await act(async () => reject(new Error("the daemon is busy")));
    expect(screen.getByText(LINE)).toBeTruthy();
  });

  it.each([
    ["a press of its close key", (close: HTMLElement) => fireEvent.click(close)],
    ["Escape on its close key", (close: HTMLElement) => fireEvent.keyDown(close, { key: "Escape" })],
  ])("gives the focus back to the Pause key after %s", async (_how, leave) => {
    vi.mocked(api.patchOutput).mockRejectedValueOnce(new Error("the daemon is busy"));
    patchSnap({ status: status() });
    // With the status popover shut: open, it takes Escape itself.
    openStrip().rerender(
      <StripSlotsProvider>
        <StatusStrip detailsOpen={false} onDetailsOpen={() => undefined} />
      </StripSlotsProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Pause lights" }));
    await screen.findByText(LINE);
    const close = screen.getByRole("button", { name: "Dismiss" });
    close.focus();
    leave(close);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Pause lights" }));
  });
});

describe("saved file set aside note in the popover (#909 A-200)", () => {
  const setAside = (dismissed = false): Fault => ({
    kind: "saved_file_set_aside",
    key: "3333333333333333",
    affected: "config.toml could not be read and was reset.",
    cause: "It was damaged or written by a newer version of canvas-rgb, so defaults were used.",
    fix: "The old file is kept as config.toml.20261224-235000.corrupt in the canvas-rgb settings folder.",
    dismissed,
  });

  it("shows the file name, copy name and Dismiss button in the popover", () => {
    patchSnap({ status: status({ faults: [setAside(false)] }) });
    openStrip();
    expect(mark().textContent).toContain("1 warning");
    expect(problemText()).toContain("config.toml could not be read and was reset.");
    expect(problemText()).toContain("config.toml.20261224-235000.corrupt");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(dismissFault).toHaveBeenCalledWith("3333333333333333");
  });

  it("shows dismissed and offers Show again after dismissing", () => {
    patchSnap({ status: status({ faults: [setAside(true)] }) });
    openStrip();
    expect(mark().textContent).toContain("1 warning, dismissed");
    expect(screen.getByRole("button", { name: "Show again" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show again" }));
    expect(showAgain).toHaveBeenCalledWith("3333333333333333");
  });

  it("moves focus to the replacement button after Dismiss and after Show again", async () => {
    patchSnap({ status: status({ faults: [setAside(false)] }) });
    openStrip();
    const dismiss = screen.getByRole("button", { name: "Dismiss" });
    dismiss.focus();
    expect(document.activeElement).toBe(dismiss);
    await act(async () => {
      fireEvent.click(dismiss);
      patchSnap({ status: status({ faults: [setAside(true)] }) });
    });
    const show = await screen.findByRole("button", { name: "Show again" });
    expect(document.activeElement).toBe(show);

    await act(async () => {
      fireEvent.click(show);
      patchSnap({ status: status({ faults: [setAside(false)] }) });
    });
    const back = await screen.findByRole("button", { name: "Dismiss" });
    expect(document.activeElement).toBe(back);
  });
});

describe("strip mark wording, details spacing, and search shortcut", () => {
  it("supplies short text on the icon for a single warning without a count", () => {
    patchSnap({
      status: status({ devices_connected: 12, devices_total: 13 }),
      devices: [{ id: "a", name: "Strip", connected: false, zones: [] }] as never,
    });
    openStrip();
    const icon = mark().querySelector(".strip-mark-icon") as HTMLElement;
    expect(icon.getAttribute("data-short")).toBe("1 device away");
    expect(icon.getAttribute("data-count")).toBeNull();
  });

  it("renders away device names inside the same text node after the colon", () => {
    patchSnap({
      status: status({ devices_connected: 12, devices_total: 13 }),
      devices: [{ id: "a", name: "Strip", connected: false, zones: [] }] as never,
    });
    openStrip();
    const li = document.querySelector(".strip-details-problems li") as HTMLElement;
    expect(li.children).toHaveLength(1);
    expect(li.children[0]!.textContent).toBe("1 device not connected: Strip");
  });

  it("names the Ctrl+K shortcut on the search button", () => {
    patchSnap({ status: status(), statusError: null, statusFault: null, effects: [], scenes: null, scenesError: null });
    render(
      <StripSlotsProvider>
        <StatusStrip onOpenPalette={() => undefined} detailsOpen={false} onDetailsOpen={() => undefined} />
      </StripSlotsProvider>,
    );
    expect(screen.getByRole("button", { name: "Search (Ctrl+K)" })).toBeTruthy();
  });
});
