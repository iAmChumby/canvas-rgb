import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { Pattern } from "@/proto/Pattern";

// #473, the Effects page's pattern editor (New effect > Pattern, or a saved pattern's tile): the
// second place a pattern is saved. It names the revision the pattern was read at like the pattern
// page does, adopts the answer's, and a stale 409 keeps the strokes. A new pattern names none.

const { api, refreshAll } = vi.hoisted(() => ({
  api: {
    putPattern: vi.fn(),
    putPatternDraft: vi.fn(),
    deleteDraft: vi.fn(),
  },
  refreshAll: vi.fn(),
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", () => ({
  refreshAll,
  refreshPatterns: vi.fn(),
  refreshLights: vi.fn(),
  useSnap: (pick: (state: { lights: null; devices: null }) => unknown) => pick({ lights: null, devices: null }),
  useServiceReturn: () => undefined,
}));
vi.mock("next/navigation", () => ({ useRouter: () => ({ push: vi.fn(), replace: vi.fn() }) }));

import { PatternNew } from "@/views/effects/PatternNew";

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
  api.putPattern.mockReset();
  api.putPatternDraft.mockReset().mockResolvedValue(status());
  api.deleteDraft.mockReset().mockResolvedValue(status({ active: false }));
  refreshAll.mockReset().mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  act(() => dismissNotifications());
});

function status(over: Partial<DraftStatus> = {}): DraftStatus {
  return { active: true, props: {}, lease_remaining_ms: 15_000, heartbeat_ms: 5_000, lease_ms: 15_000, ...over };
}

/** A ring of 12, every LED off, at the revision it was read at. */
function ring(rev: number | undefined, id = "pattern:Intake"): Pattern {
  return {
    id,
    rev,
    built_on: { led_count: 12, arrangement: "ring" },
    frames: [{ colors: Array.from({ length: 12 }, () => OFF), hold: 0 }],
    motion: { type: "none" },
  };
}

async function open(pattern: Pattern, fresh: boolean, onClose: () => void = () => {}): Promise<void> {
  render(
    <>
      <NotifyHost />
      <PatternNew pattern={pattern} fresh={fresh} taken={["pattern:Intake"]} onClose={onClose} onSaved={() => {}} />
    </>,
  );
  await screen.findByRole("button", { name: "Fill all" });
}

async function fillAndSave(): Promise<void> {
  fireEvent.click(screen.getByRole("button", { name: "Fill all" }));
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await act(async () => {});
}

function sentRev(call: number): number | undefined {
  return api.putPattern.mock.calls[call]?.[2] as number | undefined;
}

describe("the Effects page's pattern editor and another window (#473)", () => {
  it("a saved pattern names the revision it was read at, then the answer's", async () => {
    api.putPattern.mockResolvedValueOnce(ring(4)).mockResolvedValueOnce(ring(5));
    await open(ring(3), false);

    await fillAndSave();
    expect(sentRev(0)).toBe(3);

    await fillAndSave();
    expect(sentRev(1)).toBe(4);
  });

  it("a stale save says another window changed it, keeps the strokes, and the next save names its revision", async () => {
    api.putPattern
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the pattern changed in another window", undefined, undefined, {
          error: "stale",
          message: "the pattern changed in another window",
          current: ring(9),
        }),
      )
      .mockResolvedValue(ring(10));
    await open(ring(3), false);

    await fillAndSave();

    expect((await screen.findAllByText(CONFLICT_MESSAGE)).length).toBeGreaterThan(0);
    expect(screen.getByText("Unsaved changes")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await act(async () => {});
    expect(sentRev(1)).toBe(9);
  });

  it("Escape in the name field asks before painted strokes are dropped (#928)", async () => {
    const onClose = vi.fn();
    await open(ring(undefined, "pattern:new"), true, onClose);
    fireEvent.click(screen.getByRole("button", { name: "Fill all" }));
    const field = screen.getByLabelText("Name");
    field.focus();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(await screen.findByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Fill all" })).toBeTruthy();
  });

  it("Escape in the name field of an untouched new pattern closes it (#928)", async () => {
    const onClose = vi.fn();
    await open(ring(undefined, "pattern:new"), true, onClose);
    const field = screen.getByLabelText("Name");
    field.focus();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alertdialog", { name: "Unsaved changes" })).toBeNull();
  });

  it("a new pattern names no revision: its first save is a create", async () => {
    api.putPattern.mockResolvedValueOnce(ring(1, "pattern:Pattern 1"));
    await open(ring(undefined, "pattern:new"), true);

    await fillAndSave();
    expect(api.putPattern).toHaveBeenCalledTimes(1);
    expect(sentRev(0)).toBeUndefined();
  });
});
