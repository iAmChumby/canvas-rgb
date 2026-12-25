import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { useDraftOnLights } from "@/views/effects/useDraftOnLights";
import { StackSession, newEpoch } from "@/views/effects/stackDraft";
import type { Stack } from "@/proto/Stack";

// #928: the stack builder's preview fails while the service is not answering and is never resent
// on its own. When the service answers again, the builder sends the preview by itself, the
// leftover error goes, and a save lands with the rev the builder loaded (never a blind overwrite).

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?stack=Sunset%20glow&state=complete,stack");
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
});

afterEach(() => {
  cleanup();
  patchSnap({ statusError: null, statusFault: null });
  vi.restoreAllMocks();
});

describe("the stack builder when the service answers again (#928)", () => {
  it("resends the preview by itself, clears the error, and saves with the loaded rev", async () => {
    await refreshAll();

    const originalPreview = api.putStackPreview;
    let down = true;
    let previewCalls = 0;
    const previewSpy = vi.spyOn(api, "putStackPreview").mockImplementation((...args: Parameters<typeof originalPreview>) => {
      previewCalls += 1;
      if (down) {
        return Promise.reject(new ApiFailure(0, "unreachable", "canvas-rgb did not answer. It may be stopped."));
      }
      return originalPreview.apply(api, args);
    });
    const putSpy = vi.spyOn(api, "putStack");

    try {
      render(
        <>
          <NotifyHost />
          <StripSlotsProvider>
            <div className="strip-slots">
              <StripSlot kind="title" />
              <StripSlot kind="actions" />
            </div>
            <EffectsView />
          </StripSlotsProvider>
        </>,
      );
      expect(await screen.findByTestId("stack-builder")).toBeTruthy();
      // The first preview went out and failed: the builder says so.
      await waitFor(() => expect(previewCalls).toBeGreaterThan(0));
      await waitFor(() => expect(screen.getByText(/did not answer/)).toBeTruthy());
      const callsWhileDown = previewCalls;

      // The outage is declared, then the service answers again (same process or restarted).
      await act(async () => {
        patchSnap({ statusError: "canvas-rgb did not answer" });
      });
      down = false;
      await act(async () => {
        patchSnap({ statusError: null });
      });

      // No edit, no retry press: the preview was sent again by itself.
      await waitFor(() => expect(previewCalls).toBeGreaterThan(callsWhileDown));
      await waitFor(() => expect(screen.queryByText(/did not answer/)).toBeNull());

      // A save now works and carries the rev the builder loaded, so a newer version on the
      // daemon is answered with the builder's stale-write refusal, never overwritten blindly
      // (the refusal itself is covered by StackStaleWrite.test.tsx).
      fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
      await waitFor(() => expect(previewCalls).toBeGreaterThan(callsWhileDown + 1));
      fireEvent.click(screen.getByRole("button", { name: /^Save the stack/ }));
      await waitFor(() => expect(putSpy).toHaveBeenCalled());
      expect(typeof putSpy.mock.calls[0]?.[2]).toBe("number");
    } finally {
      previewSpy.mockRestore();
      putSpy.mockRestore();
    }
  }, 60_000);

  it("the draft on the lights beats again by itself when the service answers", async () => {
    vi.useFakeTimers();
    try {
      let down = false;
      let beats = 0;
      const draftSpy = vi.spyOn(api, "putDraft").mockImplementation(() => {
        beats += 1;
        if (down) {
          return Promise.reject(new ApiFailure(0, "unreachable", "canvas-rgb did not answer."));
        }
        return Promise.resolve({
          active: true,
          props: {},
          lease_remaining_ms: 15_000,
          heartbeat_ms: 1_000,
          lease_ms: 15_000,
        });
      });
      const stack = { id: "stack:Sunset glow", layers: [] } as unknown as Stack;
      const { result } = renderHook(() =>
        useDraftOnLights({
          count: 1,
          session: { current: new StackSession(newEpoch()) },
          mounted: { current: true },
          stackForServer: () => stack,
        }),
      );
      await act(async () => {
        await result.current.startDraft();
      });
      expect(result.current.draftState).toBe("running");

      // The service goes away: the next beat fails and the draft starts expiring.
      down = true;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1_000);
      });
      expect(result.current.draftState).toBe("expiring");
      expect(result.current.draftError).not.toBeNull();
      const beatsWhileDown = beats;

      // The timer must not be what saves it: with the clock stopped, the service answering
      // (the status error clearing) beats again at once.
      await act(async () => {
        patchSnap({ statusError: "canvas-rgb did not answer" });
      });
      down = false;
      await act(async () => {
        patchSnap({ statusError: null });
      });
      await act(async () => {
        await Promise.resolve();
      });
      expect(beats).toBeGreaterThan(beatsWhileDown);
      expect(result.current.draftState).toBe("running");
      expect(result.current.draftError).toBeNull();
      draftSpy.mockRestore();
    } finally {
      vi.useRealTimers();
    }
  }, 60_000);

  it("a draft that recovers while restore polling runs is not reported as restore-error (A-116)", async () => {
    vi.useFakeTimers();
    try {
      let down = false;
      const putSpy = vi.spyOn(api, "putDraft").mockImplementation(() => {
        if (down) {
          return Promise.reject(new ApiFailure(0, "unreachable", "canvas-rgb did not answer."));
        }
        return Promise.resolve({
          active: true,
          props: {},
          lease_remaining_ms: 2_000,
          heartbeat_ms: 1_000,
          lease_ms: 2_000,
        });
      });
      let reads = 0;
      const readSpy = vi.spyOn(api, "draft").mockImplementation(() => {
        reads += 1;
        // The draft is still on the lights: the lease has not run out on the daemon yet.
        return Promise.resolve({
          active: true,
          props: {},
          lease_remaining_ms: 2_000,
          heartbeat_ms: 1_000,
          lease_ms: 2_000,
        });
      });
      const stack = { id: "stack:Sunset glow", layers: [] } as unknown as Stack;
      const { result } = renderHook(() =>
        useDraftOnLights({
          count: 1,
          session: { current: new StackSession(newEpoch()) },
          mounted: { current: true },
          stackForServer: () => stack,
        }),
      );
      await act(async () => {
        await result.current.startDraft();
      });
      expect(result.current.draftState).toBe("running");

      // A beat fails: the draft is expiring, and the lease counts down to zero.
      down = true;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1_000);
      });
      expect(result.current.draftState).toBe("expiring");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1_000);
      });
      // The countdown ended: the editor polls the daemon, once so far, and the draft is there.
      expect(result.current.draftState).toBe("restoring");
      expect(reads).toBe(1);
      const readsAtRecovery = reads;

      // The service answers again: the beat lands and the draft is running again.
      down = false;
      await act(async () => {
        patchSnap({ statusError: "canvas-rgb did not answer" });
      });
      await act(async () => {
        patchSnap({ statusError: null });
      });
      await act(async () => {
        await Promise.resolve();
      });
      expect(result.current.draftState).toBe("running");

      // Well past where the restore poll would have given up (five tries, one a second): the
      // recovered draft stays running, and no further restore read is made.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(8_000);
      });
      expect(result.current.draftState).toBe("running");
      expect(result.current.draftError).toBeNull();
      expect(reads).toBe(readsAtRecovery);
      putSpy.mockRestore();
      readSpy.mockRestore();
    } finally {
      vi.useRealTimers();
    }
  }, 60_000);
});
