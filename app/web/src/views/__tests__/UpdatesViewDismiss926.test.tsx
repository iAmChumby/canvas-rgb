import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { getSnap, patchSnap } from "@/lib/store";
import { CMD_UPDATE_DISMISS_UPDATED, CMD_UPDATE_STATE } from "@/proto/tauri";
import { UpdatesView } from "@/views/UpdatesView";
import type { UpdateState } from "@/proto/UpdateState";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function state(over: Partial<UpdateState> = {}): UpdateState {
  return {
    current_version: "0.24.0",
    auto_check: true,
    last_check: null,
    phase: { kind: "up_to_date" },
    available: null,
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    previous: null,
    went_back_to: null,
    go_back_error: null,
    ...over,
  };
}

const released = state({
  updated_to: {
    version: "0.24.0",
    notes: "### Added\n\n- A visible note (#926)",
    pub_date: null,
  },
});

afterEach(() => {
  cleanup();
  delete window.__TAURI__;
  patchSnap({ update: null });
  vi.restoreAllMocks();
});

describe("opening What's new tells the tray (A-294)", () => {
  it("retries after a failed dismiss on the next tray update and only then counts the notes seen", async () => {
    let dismisses = 0;
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === CMD_UPDATE_DISMISS_UPDATED) {
        dismisses += 1;
        if (dismisses === 1) throw new Error("the tray is busy");
        return { ...released, updated_to: null };
      }
      if (cmd === CMD_UPDATE_STATE) return state();
      return null;
    });
    window.__TAURI__ = {
      core: { invoke },
      event: { listen: vi.fn(async () => () => undefined) },
    };
    patchSnap({ update: released });
    render(<UpdatesView />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(dismisses).toBe(1);

    // The tray pushes its state again: the failed dismiss is tried again.
    await act(async () => {
      patchSnap({ update: { ...released } });
      await Promise.resolve();
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(dismisses).toBe(2);
    expect(getSnap().update?.updated_to).toBeNull();
    // The notes stay readable for this visit even after the tray cleared updated_to.
    expect(screen.getByText(/A visible note/)).toBeTruthy();
    // Once confirmed, a later push of the same release does not dismiss it again.
    await act(async () => {
      patchSnap({ update: { ...released } });
      await Promise.resolve();
    });
    expect(dismisses).toBe(2);
  });
});
