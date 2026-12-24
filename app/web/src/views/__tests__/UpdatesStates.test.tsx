// The Updates card's states (#752, #738, #739): the title says the real state, the busy key is
// the Button's own busy state, a failed check offers the retry, a disabled Skip says why, and a
// snoozed offer says it is snoozed.

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LOAD_DELAY_MS } from "@/lib/loadDelay";
import { patchSnap } from "@/lib/store";
import { UpdatesView } from "@/views/UpdatesView";
import type { UpdateState } from "@/proto/UpdateState";

const OFFERED = "0.1.1";

function state(over: Partial<UpdateState>): UpdateState {
  return {
    current_version: "0.1.0",
    auto_check: true,
    last_check: null,
    phase: { kind: "available" },
    available: null,
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    ...over,
  };
}

const offered = { version: OFFERED, notes: "", pub_date: null };
const downloading = () =>
  state({
    available: offered,
    phase: { kind: "downloading", downloaded: 4 * 1024 * 1024, total: 10 * 1024 * 1024 },
  });

function host() {
  window.__TAURI__ = {
    core: { invoke: vi.fn(async () => null) },
    event: { listen: vi.fn(async () => () => undefined) },
  };
}

beforeEach(() => patchSnap({ update: null }));

afterEach(() => {
  cleanup();
  delete window.__TAURI__;
  patchSnap({ update: null });
  vi.useRealTimers();
});

describe("the Updates card", () => {
  it("titles a failed check with the failure, not Up to date", () => {
    host();
    patchSnap({ update: state({ phase: { kind: "check_failed", reason: "offline" } }) });
    render(<UpdatesView />);
    expect(screen.getByText("Update check failed")).toBeTruthy();
    expect(screen.queryByText("Up to date")).toBeNull();
    // The key is worded for the step it retries.
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("titles a running check with the check", () => {
    host();
    patchSnap({ update: state({ phase: { kind: "checking" } }) });
    render(<UpdatesView />);
    expect(screen.getByRole("heading", { name: "Checking for updates" })).toBeTruthy();
    expect(screen.queryByText("Up to date")).toBeNull();
  });

  it("shows the update key as busy (spinner, still focusable) while the install runs", async () => {
    vi.useFakeTimers();
    host();
    patchSnap({ update: downloading() });
    render(<UpdatesView />);
    const key = screen.getByRole("button", { name: "Downloading" }) as HTMLButtonElement;
    // The Button busy pattern: aria-busy and a click guard, not disabled (it keeps focus).
    expect(key.disabled).toBe(false);
    expect(key.getAttribute("aria-busy")).toBe("true");
    expect(key.getAttribute("aria-disabled")).toBe("true");
    await act(async () => {
      await vi.advanceTimersByTime(LOAD_DELAY_MS);
    });
    expect(key.getAttribute("data-spin")).toBe("lead");
  });

  it("shows the check Update now makes first, and keeps the key when it finds a newer version (#902)", () => {
    host();
    patchSnap({ update: state({ phase: { kind: "checking" }, available: offered }) });
    render(<UpdatesView />);
    const key = screen.getByRole("button", { name: "Checking" });
    expect(key.getAttribute("aria-busy")).toBe("true");
    expect(screen.getByRole("status").textContent).toContain("Checking for updates");
    // Skip still works here: it calls the install off.
    expect((screen.getByRole("button", { name: "Skip this version" }) as HTMLButtonElement).disabled).toBe(false);
    key.focus();
    act(() =>
      patchSnap({
        update: state({ available: { ...offered, version: "0.1.2" }, phase: { kind: "downloading", downloaded: 1, total: 10 } }),
      }),
    );
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Downloading" }));
    expect(screen.getByRole("heading", { name: "canvas-rgb 0.1.2" })).toBeTruthy();
  });

  it("says why Skip is off while the update runs", () => {
    host();
    patchSnap({ update: downloading() });
    render(<UpdatesView />);
    const skip = screen.getByRole("button", { name: "Skip this version" }) as HTMLButtonElement;
    expect(skip.disabled).toBe(true);
    expect(screen.getByText("Skip is off while the update runs.")).toBeTruthy();
    expect(screen.getByText("Skip is off while the update runs.").style.visibility).toBe("");
  });

  it("keeps the Skip note's line when it does not apply, so a starting download moves nothing", () => {
    host();
    patchSnap({ update: state({ phase: { kind: "available" }, available: offered }) });
    render(<UpdatesView />);
    const note = screen.getByText("Skip is off while the update runs.", { ignore: false });
    expect(note.style.visibility).toBe("hidden");
    expect(note.getAttribute("aria-hidden")).toBe("true");
  });

  it("says a snoozed offer is snoozed", () => {
    host();
    patchSnap({ update: state({ phase: { kind: "available" }, available: offered, snoozed: true }) });
    render(<UpdatesView />);
    expect(screen.getByRole("status").textContent).toContain("Snoozed until the next check");
  });
});
