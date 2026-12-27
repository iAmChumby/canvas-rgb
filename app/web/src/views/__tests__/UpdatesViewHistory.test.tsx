// The Updates page after a skipped update (#595): What's new lists every release between the one
// you came from and the one offered, not only the newest. The bundled history is the real
// CHANGELOG.md, read at build time, so the versions below are released ones.

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { patchSnap } from "@/lib/store";
import { CAME_FROM_KEY } from "@/lib/updateFrom";
import { UpdatesView } from "@/views/UpdatesView";
import type { UpdateState } from "@/proto/UpdateState";

function state(over: Partial<UpdateState>): UpdateState {
  return {
    current_version: "0.20.0",
    auto_check: true,
    last_check: null,
    phase: { kind: "available" },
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

beforeEach(() => {
  window.localStorage.removeItem(CAME_FROM_KEY);
});

afterEach(() => {
  cleanup();
  delete window.__TAURI__;
  patchSnap({ update: null });
});

describe("the Updates page What's new", () => {
  it("lists both releases skipped, from 0.20.0 to 0.21.1, newest first", () => {
    patchSnap({
      update: state({
        available: {
          version: "0.21.1",
          notes: "### Fixed\n\n- Editor: on a phone, Scenes and Displays fit the window. (#593)",
          pub_date: "2026-11-28T00:00:00Z",
        },
      }),
    });
    render(<UpdatesView />);
    const versions = screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent);
    expect(versions).toEqual(["0.21.1", "0.21.0"]);
  });

  it("shows only the newest when the person came from the release before it", () => {
    patchSnap({
      update: state({
        current_version: "0.21.0",
        available: {
          version: "0.21.1",
          notes: "### Fixed\n\n- Editor: on a phone, Scenes and Displays fit the window. (#593)",
          pub_date: "2026-11-28T00:00:00Z",
        },
      }),
    });
    render(<UpdatesView />);
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["0.21.1"]);
  });

  it("keeps the single release view when the version it came from is not known", () => {
    patchSnap({
      update: state({
        phase: { kind: "up_to_date" },
        available: null,
        updated_to: { version: "0.21.1", notes: "### Fixed\n\n- Editor: one fix. (#593)", pub_date: null },
      }),
    });
    render(<UpdatesView />);
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["0.21.1"]);
  });
});
