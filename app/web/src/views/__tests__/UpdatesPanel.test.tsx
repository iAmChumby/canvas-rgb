import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { demoSetChannel } from "@/lib/demoUpdate";
import { patchSnap } from "@/lib/store";
import { UpdatesPanel } from "@/views/UpdatesPanel";
import type { UpdateState } from "@/proto/UpdateState";

// The Experimental builds switch (#203). The tray keeps the channel in its own file and is the
// only writer; the editor only asks it. In a plain browser there is no tray, so the demo stub
// answers and the switch can still be seen and pressed.
//
// The GPUI editor was removed on 2026-12-10, so there is no Editor choice any more, on any build.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The Editor row is a Segmented, and a Segmented measures itself with a ResizeObserver.
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const SWITCH = "Experimental builds";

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
  };
}

beforeEach(() => {
  demoSetChannel("stable");
  patchSnap({ update: null });
});

afterEach(() => {
  cleanup();
  delete window.__TAURI__;
});

describe("the Experimental builds switch", () => {
  it("says what it is in one line under its label", async () => {
    render(<UpdatesPanel />);
    await screen.findByRole("switch", { name: SWITCH });
    expect(screen.getByText("Unstable test builds, offered early")).toBeTruthy();
  });

  it("is disabled in a browser, with the reason beside the update controls (#738)", async () => {
    render(<UpdatesPanel />);
    const sw = await screen.findByRole("switch", { name: SWITCH });
    await waitFor(() => expect((sw as HTMLButtonElement).disabled).toBe(true));
    expect(screen.getByText("Update checks run in the tray app only.")).toBeTruthy();
    const checkNow = screen.getByRole("button", { name: "Check now" }) as HTMLButtonElement;
    expect(checkNow.disabled).toBe(true);
  });

  it("asks the tray for the channel and tells it the new one", async () => {
    const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "tray_prefs") return { editor: "react", channel: "stable" };
      if (cmd === "set_channel") return { editor: "react", channel: args?.channel };
      return null;
    });
    window.__TAURI__ = {
      core: { invoke },
      event: { listen: vi.fn(async () => () => undefined) },
    };
    render(<UpdatesPanel />);
    const sw = await screen.findByRole("switch", { name: SWITCH });
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("false"));
    expect(invoke).toHaveBeenCalledWith("tray_prefs");

    await act(async () => {
      fireEvent.click(sw);
    });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("set_channel", { channel: "experimental" }));
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
  });

  it("shows the channel the tray already keeps", async () => {
    const invoke = vi.fn(async (cmd: string) => {
      if (cmd === "tray_prefs") return { editor: "react", channel: "experimental" };
      return null;
    });
    window.__TAURI__ = {
      core: { invoke },
      event: { listen: vi.fn(async () => () => undefined) },
    };
    render(<UpdatesPanel />);
    const sw = await screen.findByRole("switch", { name: SWITCH });
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
  });
});

describe("the Editor choice", () => {
  it("is gone, on a stable build and on a dev build alike", async () => {
    for (const version of ["0.8.4", "0.8.5-dev.12"]) {
      patchSnap({ update: updateState(version) });
      const { unmount } = render(<UpdatesPanel />);
      await screen.findByRole("switch", { name: SWITCH });
      expect(screen.queryByRole("radiogroup", { name: "Editor" })).toBeNull();
      expect(screen.queryByText(/GPUI/)).toBeNull();
      unmount();
    }
  });
});
