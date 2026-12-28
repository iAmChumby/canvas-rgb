import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
import { patchSnap, refreshFans } from "@/lib/store";
import { FansView } from "@/views/FansView";
import { StripSlotsProvider } from "@/shell/PageHeader";

// #473, the hot limits' half: typing a "don't exceed" figure names the hot limits' revision
// from the fans status, and a stale 409 says another window changed them.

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
  vi.restoreAllMocks();
  cleanup();
  patchSnap({ fans: null, fansError: null });
});

/** The fans page, on the CPU fan in Curve mode, as FansHot.test arranges it. */
async function page() {
  window.history.replaceState({}, "", "/fans/");
  await act(async () => {
    await refreshFans();
  });
  render(
    <StripSlotsProvider>
      <main className="content">
        <FansView />
      </main>
    </StripSlotsProvider>,
  );
  await screen.findByRole("radiogroup", { name: "CPU fan mode" });
  await waitFor(() => expect(document.querySelectorAll(".curve-row").length).toBeGreaterThan(0));
}

describe("a hot limit saved over another window's save (#473)", () => {
  it("names the status's hot limits revision, then says another window changed them", async () => {
    await page();
    const shownRev = (await api.fans()).hot_limits_rev;
    expect(shownRev).toBeTypeOf("number");
    const write = vi
      .spyOn(api, "putFanHot")
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "this fan hot limits was changed in another window", undefined, undefined, {
          error: "stale",
          message: "this fan hot limits was changed in another window",
          current: { cpu_c: 72, gpu_c: null, board_c: null },
        }),
      );

    const input = await screen.findByLabelText("Don't exceed temperature");
    fireEvent.change(input, { target: { value: "70" } });
    fireEvent.blur(input);

    await waitFor(() =>
      expect(write).toHaveBeenCalledWith({ cpu_c: 70, gpu_c: null, board_c: null }, shownRev),
    );
    await waitFor(() => expect(screen.getAllByText(CONFLICT_MESSAGE).length).toBeGreaterThan(0));
    // The refresh after the refusal brings the saved limits back on screen: automatic again.
    await waitFor(() =>
      expect(
        screen.getByRole("slider", { name: "Don't exceed temperature line" }).getAttribute("aria-valuetext"),
      ).toBe("Don't exceed 74 °C · automatic"),
    );
  });
});
