import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useLeaveGuard } from "@/lib/useLeaveGuard";
import { historySettled, plainEntry } from "@/test/historyGuard";

// #473: a guard entry kept through a leave that stayed. Arming again must neither stack a second
// entry over it nor go without one when a Back took it meanwhile.

const KEY = "canvasRgbEntryTest";

afterEach(() => {
  plainEntry();
  cleanup();
  vi.restoreAllMocks();
});

function guard() {
  plainEntry();
  const hook = renderHook(
    ({ dirty }) => useLeaveGuard({ dirty, sentinel: KEY, onAsk: () => {}, isLeaving: () => true, strictEntry: true }),
    { initialProps: { dirty: true } },
  );
  const push = vi.spyOn(window.history, "pushState");
  hook.rerender({ dirty: false });
  return { hook, push };
}

describe("arming the leave guard again", () => {
  it("keeps the entry that is still up", () => {
    const { hook, push } = guard();
    hook.rerender({ dirty: true });
    expect(push).not.toHaveBeenCalled();
    expect(window.history.state?.[KEY]).toBe(true);
  });

  it("puts an entry back when a Back took it while nothing was guarded", async () => {
    const { hook } = guard();
    window.history.back();
    await historySettled();
    hook.rerender({ dirty: true });
    expect(window.history.state?.[KEY]).toBe(true);
  });
});
