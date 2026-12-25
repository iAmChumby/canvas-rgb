import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";

// #928: the pattern editor's heartbeat PUTs fail while the service is not answering and the
// failure stays on screen. When the service answers again, the editor sends its current
// document again by itself and the leftover error goes. The mock answers a 60 s heartbeat, so
// only the return can be what resends it inside this test's wait.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=patterns");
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
  } as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
  Range.prototype.getClientRects = (() =>
    ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList) as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = (() =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect) as typeof Range.prototype.getBoundingClientRect;
});

afterEach(() => {
  cleanup();
  patchSnap({ statusError: null, statusFault: null });
  vi.restoreAllMocks();
});

describe("the pattern editor when the service answers again (#928)", () => {
  it("resends the current document by itself and clears the did-not-answer error", async () => {
    const original = api.putPatternDraft;
    let down = false;
    let calls = 0;
    const spy = vi.spyOn(api, "putPatternDraft").mockImplementation(async (...args: Parameters<typeof original>) => {
      calls += 1;
      if (down) throw new ApiFailure(0, "unreachable", "canvas-rgb did not answer. It may be stopped.");
      const answer = await original.apply(api, args);
      return { ...answer, heartbeat_ms: 60_000 };
    });

    try {
      await refreshAll();
      render(
        <>
          <NotifyHost />
          <StripSlotsProvider>
            <StripSlot kind="title" />
            <StripSlot kind="actions" />
            <EffectsView />
          </StripSlotsProvider>
        </>,
      );
      fireEvent.click(await screen.findByRole("button", { name: "New effect" }));
      const menu = await screen.findByRole("dialog", { name: "New effect" });
      fireEvent.click(within(menu).getByRole("button", { name: "Pattern" }));
      const step = await screen.findByTestId("build-on");
      fireEvent.click(within(step).getByRole("button", { name: "Build on Lian Li UNI FAN · Front fan" }));
      const editor = await screen.findByLabelText(/, a pattern$/);
      fireEvent.click(within(editor).getByRole("button", { name: "Fill all" }));

      // The service goes away: a heartbeat PUT fails and the editor says so.
      down = true;
      await waitFor(() => expect(screen.getByText(/did not answer/)).toBeTruthy(), { timeout: 20_000 });
      const callsWhileDown = calls;

      // The outage is declared, then the service answers again (same process or restarted).
      await act(async () => {
        patchSnap({ statusError: "canvas-rgb did not answer" });
      });
      down = false;
      await act(async () => {
        patchSnap({ statusError: null });
      });

      await waitFor(() => expect(calls).toBeGreaterThan(callsWhileDown), { timeout: 20_000 });
      await waitFor(() => expect(screen.queryByText(/did not answer/)).toBeNull(), { timeout: 20_000 });
      // The strokes are still the editor's.
      expect(screen.getByLabelText(/, a pattern$/)).toBeTruthy();
    } finally {
      spy.mockRestore();
    }
  }, 90_000);
});
