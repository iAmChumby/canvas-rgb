// The ways the window goes away with unsaved work (#889): the Shell listens for the tray's close
// question, and the banner's Update now waits for the page's question before the installer,
// which ends the tray, can start.

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fixtureState } from "@/lib/demoUpdate";
import { cancelNavigation, continueNavigation, setNavigationGuard } from "@/lib/navigationGuard";
import { patchSnap } from "@/lib/store";
import { GlobalBanners } from "@/shell/GlobalBanners";
import { Shell } from "@/shell/Shell";

vi.mock("next/navigation", () => ({
  usePathname: () => "/",
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), prefetch: vi.fn() }),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const invoke = vi.fn(async (_cmd: string) => null);
const listen = vi.fn(async () => () => undefined);
const installs = () => invoke.mock.calls.filter((c) => c[0] === "update_install").length;

function host() {
  window.__TAURI__ = { core: { invoke }, event: { listen } };
}

afterEach(() => {
  cleanup();
  setNavigationGuard(null);
  cancelNavigation();
  delete window.__TAURI__;
  invoke.mockClear();
  listen.mockClear();
});

describe("the window and unsaved work", () => {
  it("has the Shell listening for the close question", () => {
    host();
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    render(<Shell>page</Shell>);
    expect(listen.mock.calls.map((c) => (c as unknown[])[0])).toContain("canvas://close-ask");
  });

  it("starts no install until the page lets go", () => {
    host();
    patchSnap({ update: fixtureState("available") });
    setNavigationGuard(() => false);
    render(<GlobalBanners />);
    fireEvent.click(screen.getByRole("button", { name: "Update now" }));
    expect(installs()).toBe(0);
    continueNavigation();
    expect(installs()).toBe(1);
  });
});
