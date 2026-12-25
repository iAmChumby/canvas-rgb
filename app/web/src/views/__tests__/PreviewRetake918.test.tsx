import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { usePreview } from "@/views/effects/usePreview";
import { StackSession, newEpoch } from "@/views/effects/stackDraft";
import type { Stack } from "@/proto/Stack";
import type { StackLayerStatus } from "@/proto/StackLayerStatus";

// A-123 (#918): retaking the preview starts a new session whose seq starts again at 1. The
// applied-sequence guard must start with it, or the retaken preview's answers are dropped as
// stale for as many edits as the old session made; and an answer from the superseded session
// must not mark the preview taken again.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=stack");
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const draftOf = (name: string): Stack => ({ id: "stack:Probe", name, layers: [] }) as unknown as Stack;

type PreviewArgs = Parameters<typeof api.putStackPreview>[0];
type Answer = Awaited<ReturnType<typeof api.putStackPreview>>;

describe("retaking the preview (A-123)", () => {
  it("applies the retaken session's answers, and ignores a superseded session's late answer", async () => {
    let mode: "applied" | "taken" | "hold" = "applied";
    let held: { resolve: (a: Answer) => void; args: PreviewArgs } | null = null;
    const statuses = (status: string): StackLayerStatus[] =>
      [{ id: "l1", status } as unknown as StackLayerStatus];
    const spy = vi.spyOn(api, "putStackPreview").mockImplementation((args: PreviewArgs) => {
      if (mode === "hold") {
        return new Promise<Answer>((resolve) => {
          held = { resolve, args };
        });
      }
      if (mode === "taken") {
        return Promise.resolve({
          applied: false,
          epoch: "anotherwindow0000",
          seq: 99,
          layers: [],
          running: false,
        } as unknown as Answer);
      }
      return Promise.resolve({
        applied: true,
        epoch: args.epoch,
        seq: args.seq,
        layers: statuses("running"),
        running: true,
      } as unknown as Answer);
    });
    const session = { current: new StackSession(newEpoch()) };
    const setStatuses = vi.fn();
    const { result, rerender } = renderHook(
      ({ draft }: { draft: Stack }) =>
        usePreview({
          phase: "ready",
          draft,
          session,
          mounted: { current: true },
          stackForServer: () => draft,
          setStatuses,
        }),
      { initialProps: { draft: draftOf("one") } },
    );
    // The first send applies at once; two more edits queue behind the debounce.
    await waitFor(() => expect(setStatuses).toHaveBeenCalledTimes(1));
    rerender({ draft: draftOf("two") });
    await waitFor(() => expect(setStatuses).toHaveBeenCalledTimes(2), { timeout: 3000 });
    rerender({ draft: draftOf("three") });
    await waitFor(() => expect(setStatuses).toHaveBeenCalledTimes(3), { timeout: 3000 });

    // Another window takes the preview.
    mode = "taken";
    rerender({ draft: draftOf("four") });
    await waitFor(() => expect(result.current.previewTaken).toBe(true), { timeout: 3000 });

    // Retake: the new session's seq starts at 1 again, and its answer must apply.
    mode = "applied";
    setStatuses.mockClear();
    act(() => result.current.retakePreview());
    await waitFor(() => expect(setStatuses).toHaveBeenCalledWith({ l1: expect.objectContaining({ id: "l1" }) }));
    expect(result.current.previewTaken).toBe(false);

    // A PUT from the superseded session lands late, answered in the new session's epoch: it
    // must not mark the preview taken again.
    mode = "hold";
    act(() => result.current.retryPreview());
    await waitFor(() => expect(held).not.toBeNull());
    mode = "applied";
    act(() => result.current.retakePreview());
    await waitFor(() => expect(result.current.previewTaken).toBe(false));
    act(() => {
      held?.resolve({
        applied: false,
        epoch: session.current?.epoch,
        seq: 1,
        layers: [],
        running: false,
      } as unknown as Answer);
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(result.current.previewTaken).toBe(false);
    spy.mockRestore();
  }, 30_000);
});
