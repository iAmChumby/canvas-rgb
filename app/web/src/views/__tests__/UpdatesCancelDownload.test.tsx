// Cancel download (#752): the key exists only while a download runs, sends update_cancel, and
// leaves the stopped line with the version still on offer and the Install key focused.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
    available: { version: OFFERED, notes: "", pub_date: null },
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    ...over,
  };
}

const downloading = () => state({ phase: { kind: "downloading", downloaded: 4, total: 10 } });
const stopped = () => state({ phase: { kind: "available" } });

function host(invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>) {
  window.__TAURI__ = { core: { invoke }, event: { listen: vi.fn(async () => () => undefined) } };
}

/** The line the status region shows (the hidden size copy sits outside it). */
const statusLine = () => screen.getByRole("status").textContent ?? "";

beforeEach(() => patchSnap({ update: null }));

afterEach(() => {
  cleanup();
  delete window.__TAURI__;
  patchSnap({ update: null });
});

describe("Cancel download", () => {
  it("is absent outside a download", () => {
    host(vi.fn(async () => stopped()));
    patchSnap({ update: stopped() });
    render(<UpdatesView />);
    expect(screen.queryByRole("button", { name: "Cancel download" })).toBeNull();
  });

  it("sends update_cancel while downloading, then shows the stopped line and focuses Install", async () => {
    const invoke = vi.fn(async (cmd: string) => (cmd === "update_cancel" ? stopped() : null));
    host(invoke);
    patchSnap({ update: downloading() });
    render(<UpdatesView />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Cancel download" }));
    });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("update_cancel", undefined));
    await waitFor(() =>
      expect(statusLine()).toBe(
        `Download stopped. ${OFFERED} is still on offer; Update now starts it again from the beginning.`,
      ),
    );
    expect(screen.queryByRole("button", { name: "Cancel download" })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Update now" })));
  });

  it("does nothing on Escape", async () => {
    const invoke = vi.fn(async (cmd: string) => (cmd === "update_cancel" ? stopped() : downloading()));
    host(invoke);
    patchSnap({ update: downloading() });
    render(<UpdatesView />);
    const cancel = screen.getByRole("button", { name: "Cancel download" });
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.keyDown(cancel, { key: "Escape" });
    await act(async () => {
      await Promise.resolve();
    });
    expect(invoke.mock.calls.some(([cmd]) => cmd === "update_cancel")).toBe(false);
    expect(screen.getByRole("button", { name: "Cancel download" })).toBeTruthy();
  });

  it("clears the stopped line when Install is pressed", async () => {
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "update_cancel") return stopped();
      if (cmd === "update_install") return downloading();
      return null;
    });
    host(invoke);
    patchSnap({ update: downloading() });
    render(<UpdatesView />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Cancel download" }));
    });
    await waitFor(() => expect(statusLine()).toContain("Download stopped."));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Update now" }));
    });
    await waitFor(() => expect(statusLine()).not.toContain("Download stopped."));
    expect(invoke).toHaveBeenCalledWith("update_install", undefined);
  });

  it("drops the stopped line once the version is skipped: it is no longer on offer", async () => {
    const invoke = vi.fn(async (cmd: string) => (cmd === "update_cancel" ? stopped() : null));
    host(invoke);
    patchSnap({ update: downloading() });
    render(<UpdatesView />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Cancel download" }));
    });
    await waitFor(() => expect(statusLine()).toContain("Download stopped."));
    act(() => patchSnap({ update: state({ skipped_version: OFFERED }) }));
    await waitFor(() => expect(statusLine()).not.toContain("Download stopped."));
  });
});
