import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// The checklist on the page (#579): beside Scenes while the onboarding is not finished, the two
// keys with their lifetimes, and Help's way back.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {} }),
  usePathname: () => "/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children, prefetch: _prefetch, ...rest }: { href: string; children?: ReactNode; prefetch?: boolean }) => {
    void _prefetch;
    return (
      <a href={href} {...rest}>
        {children}
      </a>
    );
  },
}));

const { api } = vi.hoisted(() => ({ api: { completeOnboarding: vi.fn(), hardware: vi.fn(async () => ({ rows: [] })), status: vi.fn(), unknownDevices: vi.fn(async () => ({ devices: [], other: [] })) } }));
vi.mock("@/lib/endpoints", () => ({ api }));

import { NotifyHost } from "@/components/Notify";
import { patchSnap, refreshStatus } from "@/lib/store";
import { chainLaterThisLaunch, markHelloSeen, offerSetupAgain, shouldOpen } from "@/views/editor/flow";
import { setHeaderTakeover } from "@/views/editor/takeover";
import { SetupHelpRow } from "@/views/setup/SetupHelpRow";
import { SetupLayout } from "@/views/setup/SetupLayout";
import type { Status } from "@/proto/Status";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});

const status = (over: Partial<Status> = {}): Status =>
  ({
    devices_connected: 3,
    devices_total: 3,
    conflicts: [],
    openrgb: "connected",
    service: "down",
    active_scene: { id: "main", name: "Main" },
    active_effects: ["aurora"],
    onboarding_complete: false,
    ...over,
  }) as Status;

const fix = vi.fn();
const mount = () =>
  render(
    <SetupLayout onTroubleshoot={fix}>
      <p>the page</p>
    </SetupLayout>,
  );

const panel = () => screen.queryByRole("complementary", { name: "Setup checklist" });

beforeEach(() => {
  window.localStorage.clear();
  window.sessionStorage.clear();
  api.completeOnboarding.mockReset().mockResolvedValue(undefined);
  api.status.mockReset();
});

afterEach(() => {
  cleanup();
  patchSnap({ status: null, fans: null });
});

// In order: "Not now" holds for the page's life until Help asks again. This page was loaded
// with no hello seen, so it is a first launch throughout (`SetupReturning.test.tsx` is the next one).
describe("the setup checklist", () => {
  it("never says Welcome back on a first launch, even once the hello is left", async () => {
    patchSnap({ status: status() });
    mount();
    await act(async () => {
      markHelloSeen();
    });
    const aside = panel()!;
    expect(within(aside).getByRole("heading", { name: "Setup checklist" })).toBeTruthy();
    expect(within(aside).getAllByRole("listitem")).toHaveLength(4);
    expect(within(aside).getByTestId("setup-count").textContent).toBe("2/4");
    // Each key names its lifetime, and the line under them says where the way back is.
    expect(within(aside).getByRole("button", { name: "Not now (returns next launch)" })).toBeTruthy();
    expect(within(aside).getByRole("button", { name: "Finish setup" })).toBeTruthy();
    expect(within(aside).getByText("Finish setup ends the checklist; Help and About opens it again.")).toBeTruthy();
    expect(screen.getByText("the page")).toBeTruthy();
  });

  it("ticks in place: the rows keep their order, and Finish setup ends the onboarding", async () => {
    patchSnap({ status: status() });
    api.status.mockResolvedValue(status({ onboarding_complete: true, active_effects: ["fire"] }));
    mount();
    const order = () => screen.getAllByRole("listitem").map((li) => li.getAttribute("data-row"));
    const before = order();
    await act(async () => {
      patchSnap({ status: status({ active_effects: ["fire"] }) });
    });
    expect(order()).toEqual(before);
    // The fan service is away: that row cannot be checked and does not hold Finish setup back.
    expect(screen.getByRole("heading", { name: "Set up." })).toBeTruthy();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    expect(api.completeOnboarding).toHaveBeenCalledTimes(1);
    expect(panel()).toBeNull();
  });

  // Every state still has the one key that ends the onboarding, whatever the rows say.
  it.each([
    ["no lights", { devices_connected: 0, devices_total: 0, active_effects: ["fire"] }],
    ["safe start", { safe_start: { active: true, reason: "user_chose" as const, unclean_streak: 0 } }],
    ["Aurora kept", {}],
  ])("ends the onboarding from Finish setup with %s", async (name, over) => {
    patchSnap({ status: status(over) });
    api.status.mockResolvedValue(status({ ...over, onboarding_complete: true }));
    mount();
    if (name === "Aurora kept") {
      // Why the key is not the primary one is on the page, beside it.
      const effectRow = screen.getAllByRole("listitem").find((li) => li.getAttribute("data-row") === "effect")!;
      expect(effectRow.textContent).toContain("Aurora, the first-run effect");
      expect(effectRow.textContent).toContain("Pick any other effect on Scenes to tick this.");
    }
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    expect(api.completeOnboarding).toHaveBeenCalledTimes(1);
    expect(panel()).toBeNull();
  });

  it("offers the way out of an empty PC on the lights row", () => {
    patchSnap({ status: status({ devices_connected: 0 }) });
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Fix" }));
    expect(fix).toHaveBeenCalled();
  });

  const conflict = { kind: "signal_rgb" as const, process: true, service: false };
  const lightsRow = () =>
    screen.getAllByRole("listitem").find((li) => li.getAttribute("data-row") === "lights")!;

  it("shows Check again on the lights row only while SignalRGB conflicts, instead of Fix", () => {
    patchSnap({ status: status({ conflicts: [conflict] }) });
    mount();
    const aside = panel()!;
    expect(within(lightsRow()).getByRole("button", { name: "Check again" })).toBeTruthy();
    expect(within(aside).queryByRole("button", { name: "Fix" })).toBeNull();
    expect(lightsRow().textContent).toContain("SignalRGB has your lights.");
  });

  it("shows no Check again key when there is no conflict", () => {
    patchSnap({ status: status({ devices_connected: 0 }) });
    mount();
    expect(panel()!.querySelector("[data-row='lights']")?.textContent).not.toContain("Check again");
    expect(within(panel()!).queryByRole("button", { name: "Check again" })).toBeNull();
  });

  it("Check again re-reads the status once, waits honestly, and the row updates when the conflict clears", async () => {
    patchSnap({ status: status({ conflicts: [conflict] }) });
    const pending: Array<(s: Status) => void> = [];
    api.status.mockImplementation(() => new Promise<Status>((resolve) => pending.push(resolve)));
    mount();
    const key = within(lightsRow()).getByRole("button", { name: "Check again" });
    const before = api.status.mock.calls.length;
    await act(async () => {
      fireEvent.click(key);
    });
    // One fresh read, and the key is pending, not pressable again.
    expect(api.status.mock.calls.length).toBe(before + 1);
    expect(key.getAttribute("aria-busy")).toBe("true");
    fireEvent.click(key);
    expect(api.status.mock.calls.length).toBe(before + 1);
    // The daemon now answers without the conflict: the row ticks and the key goes.
    await act(async () => {
      pending.forEach((resolve) => resolve(status({ conflicts: [] })));
    });
    expect(lightsRow().textContent).toContain("3 of 3");
    expect(within(panel()!).queryByRole("button", { name: "Check again" })).toBeNull();
  });

  it("Check again stays, with its text, when the conflict remains after the re-read", async () => {
    patchSnap({ status: status({ conflicts: [conflict] }) });
    api.status.mockResolvedValue(status({ conflicts: [conflict] }));
    mount();
    const before = api.status.mock.calls.length;
    await act(async () => {
      fireEvent.click(within(lightsRow()).getByRole("button", { name: "Check again" }));
    });
    expect(api.status.mock.calls.length).toBe(before + 1);
    const key = within(lightsRow()).getByRole("button", { name: "Check again" });
    expect(key.getAttribute("aria-busy")).toBeNull();
    expect(lightsRow().textContent).toContain("SignalRGB has your lights.");
  });

  it("Check again says so in the row when the re-read does not reach the service", async () => {
    patchSnap({ status: status({ conflicts: [conflict] }) });
    api.status.mockRejectedValueOnce(new Error("connect ECONNREFUSED"));
    mount();
    const why = () => lightsRow().textContent ?? "";
    expect(why()).not.toContain("did not reach");
    await act(async () => {
      fireEvent.click(within(lightsRow()).getByRole("button", { name: "Check again" }));
    });
    expect(why()).toContain("The check did not reach canvas-rgb.");
    expect(within(lightsRow()).getByRole("button", { name: "Check again" }).getAttribute("aria-busy")).toBeNull();
    // A re-read that does answer puts the row's own sentence back.
    api.status.mockResolvedValueOnce(status({ conflicts: [conflict] }));
    await act(async () => {
      fireEvent.click(within(lightsRow()).getByRole("button", { name: "Check again" }));
    });
    expect(why()).not.toContain("did not reach");
    expect(why()).toContain("SignalRGB has your lights.");
  });

  it("stays shut after Not now, and Help opens it again", async () => {
    patchSnap({ status: status() });
    mount();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Not now (returns next launch)" }));
    });
    expect(panel()).toBeNull();
    expect(shouldOpen(status())).toBe(false);
    // One Later covers both setup surfaces (#750): the header takeover is put off as well.
    expect(chainLaterThisLaunch()).toBe(true);
    expect(api.completeOnboarding).not.toHaveBeenCalled();
    await act(async () => {
      offerSetupAgain();
    });
    expect(panel()).not.toBeNull();
  });

  // One setup surface at a time (#750): the checklist waits while the header takeover is up.
  it("is not drawn while the header takeover is up, and comes back after it", async () => {
    patchSnap({ status: status() });
    mount();
    expect(panel()).not.toBeNull();
    await act(async () => {
      setHeaderTakeover(true);
    });
    expect(panel()).toBeNull();
    await act(async () => {
      setHeaderTakeover(false);
    });
    expect(panel()).not.toBeNull();
  });

  it("is absent once the onboarding is finished, until Help asks for it", () => {
    patchSnap({ status: status({ onboarding_complete: true }) });
    mount();
    expect(panel()).toBeNull();
    cleanup();
    render(<SetupHelpRow />);
    expect(screen.getByRole("button", { name: "See it without hardware" })).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Open the checklist" }));
    cleanup();
    mount();
    expect(panel()).not.toBeNull();
  });

  // The checklist's two ways out under Alt (#796, AK-25): N is Not now, F is Finish setup, and
  // the letters underline only while Alt is held.
  it("Alt+N is Not now and Alt+F is Finish setup, letters underlined while Alt is held", async () => {
    patchSnap({ status: status() });
    mount();
    const aside = panel()!;
    expect(aside.querySelectorAll("u")).toHaveLength(0);
    fireEvent.keyDown(window, { key: "Alt" });
    expect([...aside.querySelectorAll("u")].map((letter) => letter.textContent)).toEqual(["N", "F"]);
    fireEvent.keyUp(window, { key: "Alt" });
    expect(aside.querySelectorAll("u")).toHaveLength(0);

    fireEvent.keyDown(window, { key: "n", altKey: true });
    expect(panel()).toBeNull();
    expect(shouldOpen(status())).toBe(false);
    expect(api.completeOnboarding).not.toHaveBeenCalled();
  });

  it("Alt+F finishes the setup, the same action as its click", async () => {
    patchSnap({ status: status() });
    mount();
    // The test above put setup off for this launch: Help's way back opens it again.
    await act(async () => {
      offerSetupAgain();
    });
    expect(panel()).not.toBeNull();
    fireEvent.keyDown(window, { key: "f", altKey: true });
    await act(async () => {});
    expect(api.completeOnboarding).toHaveBeenCalledTimes(1);
    expect(panel()).toBeNull();
  });
});

  it("stays closed after a saved finish when the status re-read fails (A-295)", async () => {
    patchSnap({ status: status() });
    // A clean read first, so the next failure is the first miss that keeps the old status.
    api.status.mockResolvedValueOnce(status());
    await act(async () => {
      await refreshStatus();
    });
    api.completeOnboarding.mockResolvedValueOnce(undefined);
    api.status.mockRejectedValueOnce(new Error("the daemon is not answering"));
    mount();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    expect(api.completeOnboarding).toHaveBeenCalledTimes(1);
    expect(panel()).toBeNull();
    expect(screen.queryByText(/Setup was not finished/)).toBeNull();
  });

  it("stays closed after a saved finish while the status re-read is still waiting (A-295)", async () => {
    patchSnap({ status: status() });
    api.completeOnboarding.mockResolvedValueOnce(undefined);
    api.status.mockReturnValueOnce(new Promise<Status>(() => {}));
    mount();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    expect(api.completeOnboarding).toHaveBeenCalledTimes(1);
    expect(panel()).toBeNull();
    expect(screen.queryByText(/Setup was not finished/)).toBeNull();
  });

  it("stays open and says so when the finish save itself fails (A-295)", async () => {
    patchSnap({ status: status() });
    api.completeOnboarding.mockRejectedValueOnce(new Error("the settings file is locked"));
    mount();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    expect(panel()).not.toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("Setup was not finished: the settings file is locked.");
  });

describe("Finish setup that fails (#798)", () => {
  it("says so under the keys, with no toast, and the retry clears it", async () => {
    patchSnap({ status: status() });
    api.status.mockResolvedValue(status({ onboarding_complete: true }));
    api.completeOnboarding.mockRejectedValueOnce(new Error("the settings file is locked"));
    render(<NotifyHost />);
    mount();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    const aside = panel()!;
    expect(within(aside).getByRole("alert").textContent).toBe(
      "Setup was not finished: the settings file is locked. Press Finish setup again.",
    );
    expect(document.querySelector(".notify-body")).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Finish setup" }));
    });
    expect(screen.queryByText(/Setup was not finished/)).toBeNull();
  });
});
