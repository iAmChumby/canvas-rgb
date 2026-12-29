import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { patchSnap } from "@/lib/store";
import { UpdatesPanel } from "@/views/UpdatesPanel";
import type { UpdateState } from "@/proto/UpdateState";

// The Updates panel has no channel switch (#1101) and no Editor choice (removed 2026-12-10), on
// any build.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** The tray's update state, on the version given. */
function updateState(current_version: string): UpdateState {
  return {
    current_version,
    auto_check: true,
    last_check: null,
    phase: { kind: "idle" },
    available: null,
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    previous: null,
    went_back_to: null,
    go_back_error: null,
  };
}

beforeEach(() => patchSnap({ update: null }));
afterEach(cleanup);

describe("the Updates panel", () => {
  it("says in a browser why its controls are off (#738)", async () => {
    render(<UpdatesPanel />);
    const checkNow = screen.getByRole("button", { name: "Check now" }) as HTMLButtonElement;
    await waitFor(() => expect(checkNow.disabled).toBe(true));
    expect(screen.getByText("Update checks run in the tray app only.")).toBeTruthy();
    expect(document.querySelector(".upd-status")).toBeNull();
  });

  it("has no channel switch and no Editor choice, on a release and on a dev build alike", () => {
    for (const version of ["0.8.4", "0.8.5-dev.12"]) {
      patchSnap({ update: updateState(version) });
      const { unmount } = render(<UpdatesPanel />);
      expect(screen.queryByRole("switch", { name: "Experimental builds" })).toBeNull();
      expect(screen.queryByText(/experimental|test builds/i)).toBeNull();
      expect(screen.queryByRole("radiogroup", { name: "Editor" })).toBeNull();
      unmount();
    }
  });
});
