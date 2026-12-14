import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { DeviceChecklist } from "@/components/DeviceChecklist";
import { patchSnap } from "@/lib/store";
import type { FansStatus } from "@/proto/FansStatus";
import type { Status } from "@/proto/Status";

// #580 fix pass 2 item 7: the checklist opens on the first status answer, not on whichever store
// snapshot happened to exist at mount. The fake daemon answers just after the page mounts.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/help/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children }: { href: string; children?: React.ReactNode }) => <a href={href}>{children}</a>,
}));

// #739: Try again must ask the background service again, not only re-read the cached snapshot.
const { refreshAll } = vi.hoisted(() => ({ refreshAll: vi.fn(async (): Promise<void> => undefined) }));
vi.mock("@/lib/store", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/store")>()),
  refreshAll,
}));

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
  refreshAll.mockClear();
  patchSnap({ status: null, devices: null, fans: null });
});

const fault = {
  kind: "fan_chip",
  key: "aaaabbbbccccdddd",
  affected: "Fan headers can't be driven.",
  cause: "The PawnIO driver is missing or did not load.",
  fix: "Install PawnIO, then restart canvas-rgb.",
  ignore_if: "Your motherboard sets the fans.",
  dismissed: false,
};

function statusWithFault(): Status {
  return {
    version: "0.20.0",
    openrgb: "down",
    service: "connected",
    conflicts: [],
    faults: [fault],
    devices_connected: 0,
    devices_total: 0,
  } as unknown as Status;
}

function fansWithFault(): FansStatus {
  return { chip_checked: true, chip_problem: "pawn_io_unavailable", chip: null } as unknown as FansStatus;
}

function fanRow(): HTMLElement {
  return screen.getByText("Fan chip and PawnIO").closest("li") as HTMLElement;
}

describe("the Help checklist opens on the first status answer", () => {
  it("moves from Unknown to Problem when the daemon answers after mount", () => {
    patchSnap({ status: null, devices: null, fans: null });
    render(<DeviceChecklist />);
    expect(fanRow().getAttribute("data-verdict")).toBe("Unknown");

    act(() => {
      patchSnap({ status: statusWithFault(), devices: [], fans: fansWithFault() });
    });
    expect(fanRow().getAttribute("data-verdict")).toBe("Problem");
    expect(fanRow().textContent).toContain(fault.cause);
  });

  it("holds that verdict until Try again, even if a later poll changes the store", async () => {
    act(() => {
      patchSnap({ status: statusWithFault(), devices: [], fans: fansWithFault() });
    });
    render(<DeviceChecklist />);
    expect(fanRow().getAttribute("data-verdict")).toBe("Problem");

    act(() => {
      patchSnap({ status: { ...statusWithFault(), faults: [] }, fans: null });
    });
    expect(fanRow().getAttribute("data-verdict")).toBe("Problem");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Try again/ }));
    });
    expect(fanRow().getAttribute("data-verdict")).toBe("Unknown");
  });

  it("scrolls itself into view when another page's link lands on #checklist", () => {
    const scroll = vi.fn();
    const was = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = scroll;
    window.history.replaceState({}, "", "/help/#checklist");
    try {
      patchSnap({ status: statusWithFault(), devices: [], fans: fansWithFault() });
      render(<DeviceChecklist />);
      expect(scroll).toHaveBeenCalledTimes(1);
    } finally {
      Element.prototype.scrollIntoView = was;
      window.history.replaceState({}, "", "/help/");
    }
  });
});

describe("Try again re-reads from the background service (#739)", () => {
  it("asks for a fresh read and says when it checked", async () => {
    render(<DeviceChecklist />);
    // Nothing claims a check before one happened.
    expect(screen.queryByText(/Checked at/)).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Try again/ }));
    });
    expect(refreshAll).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/Checked at/)).toBeTruthy();
  });

  it("is busy while the re-read is out", async () => {
    let finish!: () => void;
    refreshAll.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    render(<DeviceChecklist />);
    fireEvent.click(screen.getByRole("button", { name: /Try again/ }));
    expect(screen.getByRole("button", { name: /Try again/ }).getAttribute("aria-busy")).toBe("true");
    await act(async () => {
      finish();
    });
    expect(screen.getByRole("button", { name: /Try again/ }).getAttribute("aria-busy")).toBeNull();
  });
});
