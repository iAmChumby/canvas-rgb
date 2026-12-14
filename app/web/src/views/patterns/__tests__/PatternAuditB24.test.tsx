import { readFileSync } from "node:fs";
import path from "node:path";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { Pattern } from "@/proto/Pattern";

// The pattern editor's audit batch (B24): what the person sees and what the keys do.
//   #724 the device takes the keys: a dot cursor, arrows to move it, Space to paint it
//   #725 a gradient stop is 16 px drawn with a 32 px press area
//   #731 the fade pace is named by its outcome
//   #732 a hold reads "500 ms", like the field beside it
//   #734 opening a pattern shows a wait mark, not a frozen sentence
//   #735 a failed open offers Try again; a failed save is said once
//   #737 Undo and Redo name the change they take back
//   #738 a disabled Play preview says why in the note row
//   #741 unsaved work is a word beside the dot
//   #742 the colour sits with the paint keys
//   #743 the keys keep their words on a phone
//   #744 the new pattern's name field has a visible caption
//   #747 an empty library is an empty state, not a failure

const { api, refreshPatterns, refreshLights, refreshAll, push } = vi.hoisted(() => ({
  api: {
    pattern: vi.fn(),
    patterns: vi.fn(),
    putPattern: vi.fn(),
    putPatternDraft: vi.fn(),
    deleteDraft: vi.fn(),
  },
  refreshPatterns: vi.fn(),
  refreshLights: vi.fn(),
  refreshAll: vi.fn(),
  push: vi.fn(),
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", () => ({
  refreshPatterns,
  refreshLights,
  refreshAll,
  useSnap: (pick: (state: { lights: null; devices: null }) => unknown) => pick({ lights: null, devices: null }),
}));
vi.mock("next/navigation", () => ({ useRouter: () => ({ push, replace: vi.fn() }) }));

import { PatternEditorPage } from "@/views/patterns/PatternEditorPage";
import { PatternEditor } from "@/views/patterns/PatternEditor";
import { PatternNew } from "@/views/effects/PatternNew";
import { layoutDots, type Dot } from "@/views/patterns/dotLayout";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OFF = "#000000";
const BOX = 400;

beforeAll(() => {
  if (!("PointerEvent" in window)) {
    class PE extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
  const captured = new Set<number>();
  Element.prototype.setPointerCapture = (id: number) => void captured.add(id);
  Element.prototype.releasePointerCapture = (id: number) => void captured.delete(id);
  Element.prototype.hasPointerCapture = (id: number) => captured.has(id);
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
  api.pattern.mockReset().mockResolvedValue(ring());
  api.patterns.mockReset().mockResolvedValue({ patterns: [ring()] });
  api.putPattern.mockReset();
  api.putPatternDraft.mockReset().mockResolvedValue(status());
  api.deleteDraft.mockReset().mockResolvedValue(status({ active: false }));
  refreshPatterns.mockReset().mockResolvedValue(undefined);
  refreshLights.mockReset().mockResolvedValue(undefined);
  refreshAll.mockReset().mockResolvedValue(undefined);
  push.mockReset();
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

/** A ring of 12, every LED off. */
function ring(): Pattern {
  return {
    id: "pattern:Intake",
    built_on: { led_count: 12, arrangement: "ring" },
    frames: [{ colors: Array.from({ length: 12 }, () => OFF), hold: 0 }],
    motion: { type: "none" },
  };
}

/** Renders the editor with a canvas measured at 400 x 400 and the dots that box gives. */
function show(pattern: Pattern = ring()): { view: ReturnType<typeof render>; canvas: HTMLCanvasElement; dots: Dot[] } {
  const view = render(<PatternEditor pattern={pattern} onSave={vi.fn()} onCancel={vi.fn()} />);
  const canvas = view.container.querySelector("canvas") as HTMLCanvasElement;
  const rect = { left: 0, top: 0, width: BOX, height: BOX, right: BOX, bottom: BOX, x: 0, y: 0, toJSON() {} } as DOMRect;
  canvas.getBoundingClientRect = () => rect;
  return { view, canvas, dots: layoutDots(pattern.built_on, BOX, BOX) };
}

describe("the device's keys (#724)", () => {
  it("takes a tab stop, moves a cursor with the arrows and says which LED it is on", () => {
    const { canvas } = show();
    expect(canvas.getAttribute("tabindex")).toBe("0");
    fireEvent.focus(canvas);
    fireEvent.keyDown(canvas, { key: "ArrowRight" });
    expect(screen.getByText("LED 2 of 12, #000000")).toBeTruthy();
    fireEvent.keyDown(canvas, { key: "ArrowDown" });
    expect(screen.getByText("LED 3 of 12, #000000")).toBeTruthy();
    fireEvent.keyDown(canvas, { key: "ArrowLeft" });
    expect(screen.getByText("LED 2 of 12, #000000")).toBeTruthy();
  });

  it("paints the LED under the cursor with the tool in hand on Space", () => {
    const { canvas } = show();
    fireEvent.focus(canvas);
    fireEvent.keyDown(canvas, { key: "ArrowRight" });
    fireEvent.keyDown(canvas, { key: " " });
    // The all-off pattern starts with white in hand: LED 2 is white now, and the line says so.
    expect(screen.getByText("LED 2 of 12, #ffffff")).toBeTruthy();
    // The dot next to it is untouched.
    fireEvent.keyDown(canvas, { key: "ArrowLeft" });
    expect(screen.getByText("LED 1 of 12, #000000")).toBeTruthy();
  });
});

describe("the note row (#738)", () => {
  it("says why Play preview is disabled, as words on the page", () => {
    show();
    const rows = [...document.querySelectorAll('[role="status"]')].map((el) => el.textContent ?? "");
    expect(rows.some((text) => text.includes("Nothing to play yet: add a second frame"))).toBe(true);
  });

  it("asks for a hold, not a frame, when there are frames but no time between them", () => {
    const pattern = ring();
    pattern.frames = [pattern.frames[0]!, { ...pattern.frames[0]!, hold: 0 }];
    show(pattern);
    const rows = [...document.querySelectorAll('[role="status"]')].map((el) => el.textContent ?? "");
    expect(rows.some((text) => text.includes("Nothing to play yet: give a frame a hold"))).toBe(true);
  });
});

describe("the tools (#737, #741, #742)", () => {
  it("Undo and Redo name the change they take back", () => {
    const { canvas, dots } = show();
    const dot = dots[3]!;
    fireEvent.pointerDown(canvas, { clientX: dot.x, clientY: dot.y, pointerId: 1 });
    fireEvent.pointerUp(canvas, { pointerId: 1 });
    expect(screen.getByRole("button", { name: "Undo colour stroke" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add frame" }));
    expect(screen.getByRole("button", { name: "Undo add frame" })).toBeTruthy();
  });

  it("shows the unsaved state as a word beside the dot, not only a dot", () => {
    show();
    fireEvent.click(screen.getByRole("button", { name: "Fill all" }));
    const word = screen.getByText("Unsaved changes");
    expect(word.closest(".sr-only")).toBeNull();
  });

  it("keeps the colour field in the tool group, beside the keys that paint with it", () => {
    show();
    const swatch = screen.getByRole("button", { name: "Colour" });
    expect(swatch.closest('[aria-label="Tools"]')).toBeTruthy();
  });
});

describe("the frame strip (#731, #732)", () => {
  it("names each fade pace by what the fade does, with one line saying what the row changes", () => {
    show({
      ...ring(),
      frames: [
        { colors: Array.from({ length: 12 }, () => OFF), hold: 500 },
        { colors: Array.from({ length: 12 }, () => OFF), hold: 500 },
      ],
    });
    fireEvent.click(screen.getByRole("button", { name: /^Frame 1 to 2:/ }));
    const panel = screen.getByRole("dialog", { name: "Transition after frame 1" });
    for (const word of ["Even", "Slow start", "Slow end", "Slow both ends"]) {
      expect(screen.getByRole("radio", { name: word })).toBeTruthy();
    }
    expect(panel.textContent).toContain("Fade pace");
    expect(panel.textContent).toContain("How the fade moves");
  });

  it("writes a hold and a fade as a number and its unit, with a space", () => {
    show({
      ...ring(),
      frames: [
        { colors: Array.from({ length: 12 }, () => OFF), hold: 500 },
        { colors: Array.from({ length: 12 }, () => OFF), hold: 300 },
      ],
    });
    expect(screen.getByText("500 ms")).toBeTruthy();
    expect(screen.getAllByText("300 ms").length).toBeGreaterThan(0);
  });
});

describe("the page (#734, #735, #747)", () => {
  it("shows a wait mark beside the opening sentence", async () => {
    api.pattern.mockReturnValue(new Promise<Pattern>(() => {}));
    const view = render(<PatternEditorPage />);
    expect(screen.getAllByText(/Opening the pattern/).length).toBeGreaterThan(0);
    expect(view.container.querySelector(".wait-mark")).not.toBeNull();
  });

  it("offers Try again when the open failed, and the retry opens the editor", async () => {
    api.pattern.mockRejectedValueOnce(new Error("the pattern could not be read")).mockResolvedValue(ring());
    render(<PatternEditorPage />);
    const retry = await screen.findByRole("button", { name: /Try again/ });
    fireEvent.click(retry);
    expect(await screen.findByRole("button", { name: "Fill all" })).toBeTruthy();
    expect(api.pattern).toHaveBeenCalledTimes(2);
  });

  it("says a failed save once, in the editor's row, with no toast repeating it", async () => {
    api.putPattern.mockRejectedValue(
      new ApiFailure(409, "stale", "the pattern changed in another window", undefined, undefined, {
        error: "stale",
        message: "the pattern changed in another window",
        current: ring(),
      }),
    );
    render(
      <>
        <NotifyHost />
        <PatternEditorPage />
      </>,
    );
    await screen.findByRole("button", { name: "Fill all" });
    fireEvent.click(screen.getByRole("button", { name: "Fill all" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // The library publishes a message on its next tick: give it one, so a toast would be there.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(screen.getAllByText(CONFLICT_MESSAGE)).toHaveLength(1);
  });

  it("shows an empty library as a first screen with a way to start, not as an error", async () => {
    window.history.replaceState({}, "", "/patterns/");
    api.patterns.mockResolvedValue({ patterns: [] });
    render(<PatternEditorPage />);
    expect(await screen.findByText("No patterns yet")).toBeTruthy();
    expect(screen.queryByText(/there are no patterns yet/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "New pattern" }));
    // The pattern creator lives in the effects view: the key goes there.
    expect(push).toHaveBeenCalledWith("/effects/");
  });
});

describe("the new pattern's name (#744)", () => {
  it("has a visible caption as well as the input's accessible name", async () => {
    render(
      <PatternNew pattern={ring()} fresh taken={["pattern:Intake"]} onClose={() => {}} onSaved={() => {}} />,
    );
    await screen.findByRole("button", { name: "Fill all" });
    expect(screen.getByLabelText("Name")).toBeTruthy();
    // The word is drawn, not only in the input's aria-label.
    expect(screen.getByText("Name")).toBeTruthy();
  });
});

describe("the stylesheet (#725, #743)", () => {
  const css = readFileSync(path.join(__dirname, "..", "patterns.module.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

  it("gives a gradient stop a press area past the 24 px floor while it stays 16 px drawn", () => {
    const stop = /\.stop\s*\{([^}]*)\}/.exec(css)![1]!;
    expect(stop).toMatch(/width:\s*16px/);
    expect(stop).toMatch(/height:\s*16px/);
    const hit = /\.stop::after\s*\{([^}]*)\}/.exec(css)![1]!;
    expect(hit).toMatch(/inset:\s*-8px/);
  });

  it("keeps the tool and key words on a phone", () => {
    const phone = /@media \(max-width: 520px\)\s*\{([\s\S]*?)\n\}/.exec(css)![1]!;
    expect(phone).not.toMatch(/\.toolWord/);
    expect(phone).not.toMatch(/\.keyWord/);
  });
});
