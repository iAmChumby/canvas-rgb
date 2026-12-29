import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cancelNavigation, setNavigationGuard } from "@/lib/navigationGuard";
import { patchSnap } from "@/lib/store";
import { Shell } from "@/shell/Shell";
import { UpdatesView } from "@/views/UpdatesView";
import type { UpdateState } from "@/proto/UpdateState";

// #1087: while the background service is down, the Updates page stays open (in the tray app) and
// both down pages offer a "Check for updates" link to /updates/. Outside the tray app nothing
// changes.

const { startPreview, stopPreview, pathname } = vi.hoisted(() => ({
  startPreview: vi.fn(),
  stopPreview: vi.fn(),
  pathname: { current: "/updates/" },
}));

vi.mock("next/navigation", () => ({
  usePathname: () => pathname.current,
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), prefetch: vi.fn() }),
}));

vi.mock("@/lib/preview", () => ({
  startHueTint: () => () => undefined,
  startPreview,
  stopPreview,
  onFrame: () => () => undefined,
}));

vi.mock("@/lib/liveInk", () => ({
  startLiveInk: () => () => undefined,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OFFERED = "0.1.1";

function state(over: Partial<UpdateState>): UpdateState {
  return {
    current_version: "0.1.0",
    auto_check: true,
    last_check: null,
    phase: { kind: "available" },
    available: null,
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    previous: null,
    went_back_to: null,
    go_back_error: null,
    ...over,
  };
}

const offered = { version: OFFERED, notes: "", pub_date: null };
const downloading = () =>
  state({
    available: offered,
    phase: { kind: "downloading", downloaded: 4 * 1024 * 1024, total: 10 * 1024 * 1024 },
  });

function host() {
  window.__TAURI__ = {
    core: { invoke: vi.fn(async () => null) },
    event: { listen: vi.fn(async () => () => undefined) },
  };
}

function setDown() {
  window.history.replaceState({}, "", `${pathname.current}?state=daemon-down`);
  patchSnap({ status: null, statusError: "down", statusFault: null });
}

beforeEach(() => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  globalThis.ResizeObserver ??= class {
    observe() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  pathname.current = "/updates/";
  window.history.replaceState({}, "", "/updates/");
  patchSnap({ update: null });
});

afterEach(() => {
  cleanup();
  setNavigationGuard(null);
  cancelNavigation();
  delete window.__TAURI__;
  patchSnap({ status: null, statusError: null, statusFault: null, update: null });
  window.history.replaceState({}, "", "/");
  startPreview.mockClear();
  stopPreview.mockClear();
  vi.restoreAllMocks();
});

describe("Updates while the background service is down (#1087)", () => {
  it("shows the Updates page while the service is down", async () => {
    host();
    pathname.current = "/updates/";
    setDown();
    await act(async () => {
      render(
        <Shell>
          <div data-testid="updates-child">Updates content</div>
        </Shell>,
      );
    });
    expect(screen.getByTestId("updates-child")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "canvas-rgb is not answering" })).toBeNull();
  });

  it("keeps the down page everywhere else", async () => {
    host();
    pathname.current = "/fans/";
    setDown();
    await act(async () => {
      render(
        <Shell>
          <div data-testid="fans-child">Fans content</div>
        </Shell>,
      );
    });
    expect(screen.getByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 1, name: "Fans" })).toBeTruthy();
    expect(screen.queryByTestId("fans-child")).toBeNull();
  });

  it("keeps the down page on Updates outside the tray app", async () => {
    pathname.current = "/updates/";
    setDown();
    await act(async () => {
      render(
        <Shell>
          <div data-testid="updates-child">Updates content</div>
        </Shell>,
      );
    });
    expect(screen.getByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();
    expect(screen.queryByTestId("updates-child")).toBeNull();
  });

  it("offers Check for updates on the down page", async () => {
    host();
    pathname.current = "/fans/";
    setDown();
    await act(async () => {
      render(
        <Shell>
          <div>Fans content</div>
        </Shell>,
      );
    });
    const link = screen.getByRole("link", { name: "Check for updates" });
    // Next's Link strips the trailing slash in vitest (next.config.ts sets trailingSlash: true for export).
    expect(link.getAttribute("href")).toMatch(/^\/updates\/?$/);

    // Outside the tray app the link is absent.
    cleanup();
    delete window.__TAURI__;
    setDown();
    await act(async () => {
      render(
        <Shell>
          <div>Fans content</div>
        </Shell>,
      );
    });
    expect(screen.getByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Check for updates" })).toBeNull();
  });

  it("shows a download's progress while the service is down", async () => {
    host();
    pathname.current = "/updates/";
    patchSnap({ update: downloading() });
    setDown();
    await act(async () => {
      render(
        <Shell>
          <UpdatesView />
        </Shell>,
      );
    });
    const key = screen.getByRole("button", { name: "Downloading" }) as HTMLButtonElement;
    expect(key.getAttribute("aria-busy")).toBe("true");
    expect(key.getAttribute("aria-disabled")).toBe("true");
    expect(screen.getByRole("progressbar", { name: "Update progress" }).getAttribute("aria-valuenow")).toBe("40");
    // The Shell's StatusStrip also has role="status", so target the update card's status line.
    const updateStatus = document.querySelector(".upd-state[role='status']");
    expect(updateStatus?.textContent).toContain("Downloading");
    expect(screen.getByRole("status", { name: "Status" }).textContent).toContain("Background service not running");
    expect(screen.queryByRole("heading", { name: "canvas-rgb is not answering" })).toBeNull();
  });

  it("keeps the automatic check's switch in reach while Settings cannot open", async () => {
    host();
    patchSnap({ update: state({ phase: { kind: "up_to_date" } }) });
    setDown();
    await act(async () => {
      render(<UpdatesView />);
    });
    const toggle = screen.getByRole("switch", { name: "Check for updates automatically" });
    await act(async () => toggle.click());
    expect(window.__TAURI__?.core.invoke).toHaveBeenCalledWith("update_set_auto", { enabled: false });

    // With the service answering, the switch stays in Settings only.
    await act(async () => patchSnap({ statusError: null }));
    expect(screen.queryByRole("switch", { name: "Check for updates automatically" })).toBeNull();
  });
});
