import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { api } = vi.hoisted(() => ({
  api: { putDraft: vi.fn(), deleteDraft: vi.fn(), draft: vi.fn() },
}));
vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", () => ({ useServiceReturn: () => {} }));

import { useDraftOnLights } from "@/views/effects/useDraftOnLights";
import type { Stack } from "@/proto/Stack";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const running = { active: true, props: {}, lease_remaining_ms: 15_000, heartbeat_ms: 5_000, lease_ms: 15_000 };

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("the draft on the lights, when the window closes", () => {
  it("closing the page sends the draft's delete with keepalive", async () => {
    api.putDraft.mockResolvedValue({ ...running });
    api.deleteDraft.mockResolvedValue({ ...running, active: false });
    const session = {
      current: {
        epoch: "epoch-1",
        next: () => ({ epoch: "epoch-1", seq: 1 }),
        observe: vi.fn(),
      },
    };
    const { result } = renderHook(() =>
      useDraftOnLights({
        count: 1,
        session: session as never,
        mounted: { current: true },
        stackForServer: () => ({} as Stack),
      }),
    );

    // No draft on the lights: closing sends nothing.
    window.dispatchEvent(new Event("pagehide"));
    expect(api.deleteDraft).not.toHaveBeenCalled();

    await act(async () => {
      await result.current.startDraft();
    });
    expect(result.current.draftState).toBe("running");

    act(() => void window.dispatchEvent(new Event("pagehide")));
    expect(api.deleteDraft).toHaveBeenCalledTimes(1);
    expect(api.deleteDraft).toHaveBeenCalledWith("epoch-1", { keepalive: true });
    // A window shown again before it is destroyed says the draft is off.
    expect(result.current.draftState).toBe("off");
  });
});
