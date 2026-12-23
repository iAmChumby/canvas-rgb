import { cleanup, fireEvent, render, screen, waitFor, act } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { INITIAL_SETTINGS } from "@/lib/fixtures";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
import { getSnap, patchSnap, refreshAfterOutput } from "@/lib/store";
import { SettingsView } from "@/views/SettingsView";
import type { Settings } from "@/proto/Settings";

// #473, the Settings page's half: a save names the revision the page holds, adopts the one the
// answer carries, and a stale 409 says another window changed them, takes the daemon's settings
// and puts this window's change on top once. The shell's own output changes move the same
// revision, so this window must read it again or its next save would be refused for its own work.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/",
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
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  patchSnap({ settings: null, settingsError: null, status: null, statusError: null });
  // A message outlives the page it came from; the next test would find its words twice.
  act(() => dismissNotifications());
});

/** The page on settings this window holds at `rev`. */
function page(rev: number) {
  patchSnap({ settings: { ...INITIAL_SETTINGS, rev } });
  render(
    <>
      <NotifyHost />
      <SettingsView />
    </>,
  );
}

const blackOnLock = () => screen.getByRole("switch", { name: "Black on lock and monitors off" });

describe("the Settings page and settings another window saved (#473)", () => {
  it("names the revision it holds, and the one the save answers with", async () => {
    page(4);
    const write = vi.spyOn(api, "putSettings");
    const sentRev = (call: number) => write.mock.calls[call]?.[1] as number | undefined;

    fireEvent.click(blackOnLock());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    expect(sentRev(0)).toBe(4);
    expect((write.mock.calls[0]?.[0] as Settings).black_on_lock).toBe(true);

    // The answer's revision is adopted, and the next save names it rather than the stale 4.
    await waitFor(() => expect(getSnap().settings?.rev).not.toBe(4));
    const adopted = getSnap().settings?.rev;
    fireEvent.click(blackOnLock());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(sentRev(1)).toBe(adopted);
  });

  it("says another window changed them, takes the daemon's settings and keeps this change", async () => {
    page(4);
    const theirs: Settings = { ...INITIAL_SETTINGS, rev: 9, fps: 48, warmth: 3200 };
    const write = vi
      .spyOn(api, "putSettings")
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the settings changed in another window", undefined, undefined, {
          error: "stale",
          message: "the settings changed in another window",
          current: theirs,
        }),
      );

    fireEvent.click(blackOnLock());

    expect(await screen.findByText(CONFLICT_MESSAGE)).toBeTruthy();
    // The daemon's settings are the page's now, and this window's change goes on top of them
    // once, the way the scenes page puts its unsent changes on the scene that won.
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    const [body, rev] = write.mock.calls[1] as [Settings, number | undefined];
    expect(rev).toBe(9);
    expect(body.fps).toBe(48);
    expect(body.warmth).toBe(3200);
    expect(body.black_on_lock).toBe(true);
    await waitFor(() => expect(getSnap().settings?.fps).toBe(48));
  });

  it("says beside the controls, and only there, that a change to removed settings was not saved (#798)", async () => {
    page(4);
    vi.spyOn(api, "putSettings").mockRejectedValueOnce(
      new ApiFailure(409, "stale", "the settings are gone", undefined, undefined, {
        error: "stale",
        message: "the settings are gone",
        current: null,
      }),
    );

    fireEvent.click(blackOnLock());

    expect(await screen.findByText(/removed in another window\. Your change was not saved/)).toBeTruthy();
    expect(document.querySelector(".notify-body")).toBeNull();
  });

  it("says so when the change could not be put on top of theirs either (#473)", async () => {
    page(4);
    const theirs: Settings = { ...INITIAL_SETTINGS, rev: 9 };
    const stale = () =>
      new ApiFailure(409, "stale", "the settings are stale", undefined, undefined, {
        error: "stale",
        message: "the settings are stale",
        current: theirs,
      });
    vi.spyOn(api, "putSettings").mockRejectedValueOnce(stale()).mockRejectedValueOnce(stale());

    fireEvent.click(blackOnLock());

    expect(await screen.findByText(/Your change was not saved/)).toBeTruthy();
    // #798: not said a second time in the corner.
    expect(document.querySelector(".notify-body")).toBeNull();
  });

  it("shows why when the second save could not be written (#473)", async () => {
    page(4);
    vi.spyOn(api, "putSettings")
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the settings are stale", undefined, undefined, {
          error: "stale",
          message: "the settings are stale",
          current: { ...INITIAL_SETTINGS, rev: 9 },
        }),
      )
      .mockRejectedValueOnce(new ApiFailure(500, "internal", "Couldn't save the settings."));

    fireEvent.click(blackOnLock());

    expect(await screen.findByText("Couldn't save the settings.")).toBeTruthy();
  });

  it("still shows a refusal in its own words, not as a stale write", async () => {
    page(4);
    vi.spyOn(api, "putSettings").mockRejectedValueOnce(
      new ApiFailure(409, "conflict", "the settings are being written by the daemon"),
    );

    fireEvent.click(blackOnLock());

    expect(await screen.findByText("the settings are being written by the daemon")).toBeTruthy();
    expect(screen.queryByText(CONFLICT_MESSAGE)).toBeNull();
  });

  it("holds the revision this window's own output change moved, so its save is not refused", async () => {
    // The store holds the revision the page last read.
    page(1);
    const write = vi.spyOn(api, "putSettings");
    const sentRev = (call: number) => write.mock.calls[call]?.[1] as number | undefined;

    // The shell's own control: a pause, which the daemon saves in the settings and a new
    // revision with it. The four shell controls read the settings again with this call.
    await api.patchOutput({ power: "paused", brightness: null, warmth: null });
    const daemon = await api.settings();
    await refreshAfterOutput();

    fireEvent.click(blackOnLock());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));

    // The save names the revision the daemon has now, not the one this window held before its
    // own change; and no window is said to have changed anything.
    expect(sentRev(0)).toBe(daemon.rev);
    expect(sentRev(0)).not.toBe(1);
    expect(screen.queryByText(CONFLICT_MESSAGE)).toBeNull();
  });
});

describe("quick changes while a save is out (#473)", () => {
  it("writes all of them, each on the revision the one before returned, and blames no other window", async () => {
    page(4);
    let daemon: Settings = { ...INITIAL_SETTINGS, rev: 4 };
    const waiting: (() => void)[] = [];
    let refused = 0;
    vi.spyOn(api, "putSettings").mockImplementation(
      (next, rev) =>
        new Promise((resolve, reject) =>
          waiting.push(() => {
            if (rev !== daemon.rev && ++refused)
              return reject(
                new ApiFailure(409, "stale", "stale", undefined, undefined, { error: "stale", message: "stale", current: daemon }),
              );
            daemon = { ...next, rev: (daemon.rev ?? 0) + 1 };
            resolve(daemon);
          }),
        ),
    );
    vi.spyOn(api, "settings").mockImplementation(async () => daemon);
    const quit = screen.getByRole("radio", { name: INITIAL_SETTINGS.on_quit === "black" ? "Leave last frame" : "Black" });
    fireEvent.click(blackOnLock());
    fireEvent.click(quit);
    fireEvent.click(blackOnLock());
    fireEvent.click(blackOnLock());
    for (let i = 0; i < 8; i += 1) {
      await act(() => new Promise<void>((r) => setTimeout(r, 10)));
      waiting.shift()?.();
    }
    await waitFor(() => expect(daemon.black_on_lock).toBe(!INITIAL_SETTINGS.black_on_lock));
    expect(daemon.on_quit).not.toBe(INITIAL_SETTINGS.on_quit);
    // A refusal is what says "Changed in another window": there is none.
    expect(refused).toBe(0);
    expect(getSnap().settings).toEqual(daemon);
  });
});
