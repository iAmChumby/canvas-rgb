import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
import { getSnap, patchSnap, refreshFans } from "@/lib/store";
import { FansView } from "@/views/FansView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { FanProfile } from "@/proto/FanProfile";

// #473, the fan profiles' half: Save names the revision the last save answered with, adopts the
// next one, and a stale 409 says another window changed it and takes the daemon's profile as the
// base. A refusal that is not a stale write stays the menu's own error, in its own words.

const STALE_LINE = `Default was not saved: ${CONFLICT_MESSAGE.toLowerCase()}. Press Save to save yours over it.`;

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get(this: HTMLElement) {
      return this.classList.contains("content") ? 1100 : 0;
    },
  });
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
  patchSnap({ fans: null, fansError: null });
  vi.restoreAllMocks();
  // A message outlives the page it came from; the next test would find its words twice.
  act(() => dismissNotifications());
});

/** The page, with the strip its actions stand in. The demo answers: Default and Quiet. */
async function page() {
  window.history.replaceState({}, "", "/fans/");
  await act(async () => {
    await refreshFans();
  });
  render(
    <>
      <NotifyHost />
      <StripSlotsProvider>
        <header data-testid="strip">
          <StripSlot kind="title" />
          <StripSlot kind="actions" />
        </header>
        <main className="content">
          <FansView />
        </main>
      </StripSlotsProvider>
    </>,
  );
  await screen.findByRole("button", { name: "Save Default" });
}

const saveKey = () => screen.getByRole("button", { name: "Save Default" });

describe("the fan profile Save and a profile another window saved (#473)", () => {
  it("names the revision of the headers it shows, then the one its last save answered with", async () => {
    await page();
    const write = vi.spyOn(api, "putFanProfile");
    const sentRev = (call: number) => write.mock.calls[call]?.[2] as number | undefined;
    const shown = getSnap().fans?.profile_revs?.["Default"];
    expect(shown).toBeTypeOf("number");

    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    // The fans status carries each profile's revision, so even a first save from this window
    // names the revision of the headers on screen and another window's newer save is refused.
    expect(sentRev(0)).toBe(shown);

    // The answer carries the saved profile's revision, and the next Save names it.
    const saved = await (write.mock.results[0]?.value as Promise<FanProfile>);
    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(sentRev(1)).toBe(saved.rev);
  });

  it("says another window changed it, takes the daemon's profile and saves on top of it", async () => {
    await page();
    const write = vi
      .spyOn(api, "putFanProfile")
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the profile changed in another window", undefined, undefined, {
          error: "stale",
          message: "the profile changed in another window",
          current: { name: "Default", rev: 9, headers: {} } satisfies FanProfile,
        }),
      );
    const sentRev = (call: number) => write.mock.calls[call]?.[2] as number | undefined;

    fireEvent.click(saveKey());

    expect(await screen.findByText(STALE_LINE)).toBeTruthy();
    // #798: beside the Save key, and no corner message.
    expect(document.querySelector(".notify-body")).toBeNull();
    // The headers on screen are this window's and are not touched; the daemon's revision is the
    // one the next Save names.
    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(sentRev(1)).toBe(9);
  });

  it("still shows a refusal in its own words, not as a stale write", async () => {
    await page();
    vi.spyOn(api, "putFanProfile").mockRejectedValueOnce(
      new ApiFailure(409, "conflict", "the fan service is busy"),
    );

    fireEvent.click(saveKey());

    // The message is the menu's own error, where every profile failure is said.
    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    const menu = await screen.findByRole("dialog", { name: "The fan profiles" });
    expect(await within(menu).findByText("the fan service is busy")).toBeTruthy();
    expect(menu.textContent).toContain("the fan service is busy");
    expect(screen.queryByText(CONFLICT_MESSAGE)).toBeNull();
  });
});

describe("a fan profile never saved from this window (#473)", () => {
  it("is refused when another window saved it after this status was read", async () => {
    await page();
    // Another window saved Default after the status this window shows was read: the daemon
    // answers the save, which names the status's revision, as stale.
    const write = vi.spyOn(api, "putFanProfile").mockRejectedValueOnce(
      new ApiFailure(409, "stale", "the fan profile changed in another window", undefined, undefined, {
        error: "stale",
        message: "the fan profile changed in another window",
        current: { name: "Default", rev: 4, headers: {} },
      }),
    );

    const shown = getSnap().fans?.profile_revs?.["Default"];
    expect(shown).toBeTypeOf("number");
    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    expect(write.mock.calls[0]?.[2]).toBe(shown);
    expect(await screen.findByText(STALE_LINE)).toBeTruthy();
  });
});
