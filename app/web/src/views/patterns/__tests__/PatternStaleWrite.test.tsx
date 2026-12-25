import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE, removedMessage } from "@/lib/staleWrite";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { Pattern } from "@/proto/Pattern";

// #473, the pattern editor's half: Save names the revision the pattern was read at, adopts the one
// the answer carries, and a stale 409 says another window changed it, takes the daemon's pattern
// as the base and keeps the strokes. A taken name still says so in the daemon's own words.

const { api, refreshPatterns } = vi.hoisted(() => ({
  api: {
    pattern: vi.fn(),
    patterns: vi.fn(),
    putPattern: vi.fn(),
    putPatternDraft: vi.fn(),
    deleteDraft: vi.fn(),
  },
  refreshPatterns: vi.fn(),
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", () => ({
  refreshPatterns,
  refreshLights: vi.fn(),
  useSnap: (pick: (state: { lights: null; devices: null }) => unknown) => pick({ lights: null, devices: null }),
  useServiceReturn: () => undefined,
}));
vi.mock("next/navigation", () => ({ useRouter: () => ({ push: vi.fn() }) }));

import { PatternEditorPage } from "@/views/patterns/PatternEditorPage";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OFF = "#000000";

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
  window.matchMedia = ((query: string) =>
    ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList);
});

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", () => 0);
  vi.stubGlobal("cancelAnimationFrame", () => {});
  window.history.replaceState({}, "", "/patterns/?id=pattern:Intake");
  api.pattern.mockReset().mockResolvedValue(ring(3));
  api.patterns.mockReset().mockResolvedValue({ patterns: [ring(3)] });
  api.putPattern.mockReset();
  api.putPatternDraft.mockReset().mockResolvedValue(status());
  api.deleteDraft.mockReset().mockResolvedValue(status({ active: false }));
  refreshPatterns.mockReset().mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  // A message outlives the page it came from; the next test would find its words twice.
  act(() => dismissNotifications());
});

function status(over: Partial<DraftStatus> = {}): DraftStatus {
  return {
    active: true,
    props: {},
    lease_remaining_ms: 15_000,
    heartbeat_ms: 5_000,
    lease_ms: 15_000,
    ...over,
  };
}

/** A ring of 12, every LED off, at the revision it was read at. */
function ring(rev: number, colours: string[] = Array.from({ length: 12 }, () => OFF)): Pattern {
  return {
    id: "pattern:Intake",
    rev,
    built_on: { led_count: 12, arrangement: "ring" },
    frames: [{ colors: colours, hold: 0 }],
    motion: { type: "none" },
  };
}

async function open(): Promise<void> {
  render(
    <>
      <NotifyHost />
      <PatternEditorPage />
    </>,
  );
  await screen.findByRole("button", { name: "Fill all" });
}

/** Fills every dot, so the document differs from the one the page loaded. */
function fill(): void {
  fireEvent.click(screen.getByRole("button", { name: "Fill all" }));
}

/** Presses the editor's Save key and lets the request settle. */
async function save(): Promise<void> {
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await act(async () => {});
}

/** What a save named as the revision it was made from. */
function sentRev(call: number): number | undefined {
  return api.putPattern.mock.calls[call]?.[2] as number | undefined;
}

describe("the pattern editor and a document another window saved (#473)", () => {
  it("names the revision it read, and the one the save answers with", async () => {
    api.putPattern.mockResolvedValueOnce(ring(4));
    await open();
    fill();

    await save();
    expect(sentRev(0)).toBe(3);

    await save();
    expect(sentRev(1)).toBe(4);
  });

  it("says another window changed it, takes the daemon's pattern and keeps the strokes", async () => {
    api.putPattern
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the pattern changed in another window", undefined, undefined, {
          error: "stale",
          message: "the pattern changed in another window",
          current: ring(9),
        }),
      )
      .mockResolvedValue(ring(10));
    await open();
    fill();

    await save();

    expect((await screen.findAllByText(CONFLICT_MESSAGE)).length).toBeGreaterThan(0);
    // The editor is still the page, with its strokes and their unsaved mark: nothing is lost.
    expect(screen.getByRole("button", { name: "Save" })).toBeTruthy();
    expect(screen.getByText("Unsaved changes")).toBeTruthy();

    // The daemon's pattern is the base the next save names.
    await save();
    expect(sentRev(1)).toBe(9);
  });

  it("says the pattern was removed, and the next save makes it again", async () => {
    api.putPattern
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the pattern was removed", undefined, undefined, {
          error: "stale",
          message: "the pattern was removed",
          current: null,
        }),
      )
      .mockResolvedValue(ring(1));
    await open();
    fill();

    await save();

    expect((await screen.findAllByText(removedMessage("pattern"))).length).toBeGreaterThan(0);
    // A revision that names nothing saved can never match: the next save sends none, which
    // makes the pattern again from the strokes rather than stalling.
    await save();
    expect(sentRev(1)).toBeUndefined();
  });

  it("still shows a taken name in the daemon's words, not as a stale write", async () => {
    api.putPattern.mockRejectedValueOnce(
      new ApiFailure(409, "conflict", "Intake is already another pattern's name, ignoring case"),
    );
    await open();
    fill();

    await save();

    expect(screen.getByText("Intake is already another pattern's name, ignoring case")).toBeTruthy();
    expect(screen.queryByText(CONFLICT_MESSAGE)).toBeNull();
  });
});
