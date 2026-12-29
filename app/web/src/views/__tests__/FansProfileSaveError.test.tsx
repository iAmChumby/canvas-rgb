import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { dismissNotifications } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshFans } from "@/lib/store";
import { FansView } from "@/views/FansView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { FanProfile } from "@/proto/FanProfile";

// #721: a fan profile Save the service refuses says so on the page under the strip, where the
// Save key is, instead of only inside the profiles popover, which is shut when Save is pressed.
// The popover keeps the refusal's own words, and the line clears when a save lands.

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
const REFUSAL = "Default was not saved. Nothing on this page changed.";

describe("a fan profile that fails to save (#721)", () => {
  it("says so under the strip with the popover shut, keeps the popover copy, and clears on a save that lands", async () => {
    await page();
    vi.spyOn(api, "putFanProfile")
      .mockRejectedValueOnce(new ApiFailure(409, "conflict", "the fan service is busy"))
      .mockResolvedValueOnce({ name: "Default", headers: {}, rev: 5 } satisfies FanProfile);

    fireEvent.click(saveKey());

    // The line is on the page without opening anything, and it names the profile.
    expect(await screen.findByText(REFUSAL)).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "The fan profiles" })).toBeNull();

    // A-147: the visible line says why, with the popover still shut.
    expect(await screen.findByText("the fan service is busy")).toBeTruthy();

    // The popover still keeps the refusal in its own words.
    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    const menu = await screen.findByRole("dialog", { name: "The fan profiles" });
    expect(screen.getAllByText("the fan service is busy").length).toBeGreaterThan(0);
    expect(menu.textContent).toContain("the fan service is busy");

    // The next save that lands clears the line.
    fireEvent.click(saveKey());
    await waitFor(() => expect(screen.queryByText(REFUSAL)).toBeNull());
  });

  it("a refused profile switch says so beside the profile keys with the menu shut, and the old profile stays on", async () => {
    await page();
    const spy = vi
      .spyOn(api, "switchFanProfile")
      .mockRejectedValueOnce(new ApiFailure(500, "http", "the fan service is busy"));

    fireEvent.click(screen.getByRole("radio", { name: "Quiet" }));

    expect(await screen.findByText("Could not switch to Quiet: the fan service is busy")).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "The fan profiles" })).toBeNull();
    expect(spy).toHaveBeenCalledWith("Quiet");
    // The refusal leaves the profile that was on in place.
    expect(screen.getByRole("radio", { name: "Default" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("radio", { name: "Quiet" }).getAttribute("aria-checked")).toBe("false");
  });

  it("drops the line when another profile is chosen, so it never describes a page it is not about", async () => {
    await page();
    vi.spyOn(api, "putFanProfile").mockRejectedValueOnce(new ApiFailure(409, "conflict", "the fan service is busy"));

    fireEvent.click(saveKey());
    expect(await screen.findByText(REFUSAL)).toBeTruthy();

    fireEvent.click(screen.getByRole("radio", { name: "Quiet" }));
    await waitFor(() => expect(screen.queryByText(REFUSAL)).toBeNull());
  });
});
