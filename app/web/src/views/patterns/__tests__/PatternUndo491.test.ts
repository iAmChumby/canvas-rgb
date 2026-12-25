import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { usePatternEditor } from "@/views/patterns/usePatternEditor";
import type { Arrangement } from "@/proto/Arrangement";
import type { Pattern } from "@/proto/Pattern";

// Regression tests for the second review of #491. Each one watches the pattern the editor puts
// on the draft and the light it writes, not the history array: the user sees the light's shape and
// the shape the header names, and the daemon receives the document. The write is held open so an
// edit can land while it is in flight, which is the window the review found.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OFF = "#000000";
const RED = "#ff2d55";

let frames: FrameRequestCallback[] = [];

beforeEach(() => {
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    frames.push(cb);
    return frames.length;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    frames = frames.filter((_, i) => i !== id - 1);
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** A ring of 12, `on` naming the LEDs that are not off. */
function ring(on: Record<number, string> = {}): Pattern {
  const colors = Array.from({ length: 12 }, (_, i) => on[i] ?? OFF);
  return {
    id: "pattern:Intake",
    built_on: { led_count: 12, arrangement: "ring" },
    frames: [{ colors, hold: 0 }],
    motion: { type: "none" },
  };
}

const colours = (pattern: Pattern): string[] => pattern.frames[0]?.colors ?? [];

function editor(pattern: Pattern = ring()) {
  return renderHook(() => usePatternEditor(pattern, { onDraft: () => {} }));
}

/** The serialised history queue runs on microtasks; let every queued step and frame finish. */
async function drain(): Promise<void> {
  for (let i = 0; i < 20; i++) await Promise.resolve();
  const queued = frames.splice(0, frames.length);
  for (const cb of queued) cb(0);
  for (let i = 0; i < 20; i++) await Promise.resolve();
}

describe("the pattern editor's undo window (#491)", () => {
  it("A: an edit during the undo's light write leaves the light with the pattern's shape", async () => {
    let land: () => void = () => {};
    const write = vi.fn((_id: string, fields: { arrangement?: Arrangement }) =>
      fields.arrangement === "ring"
        ? new Promise<void>((resolve) => {
            land = resolve;
          })
        : Promise.resolve(),
    );
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    expect(result.current.builtOn.arrangement).toBe("strip");

    // The undo writes the light back to a ring. Paint lands before that write resolves.
    act(() => {
      result.current.undo();
    });
    act(() => {
      result.current.stroke([1]);
    });
    await act(async () => {
      land();
      await drain();
    });

    // The light went back to a ring for the step, then forward to the strip the pattern kept.
    expect(write).toHaveBeenCalledWith("L", { arrangement: "ring" });
    expect(write).toHaveBeenLastCalledWith("L", { arrangement: "strip" });
    expect(result.current.builtOn.arrangement).toBe("strip");
  });

  it("B: two undo presses while the light write is in flight undo two steps", async () => {
    const landers: Array<() => void> = [];
    const write = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          landers.push(resolve);
        }),
    );
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    const before = [...colours(result.current.pattern)];
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    act(() => result.current.stroke([1]));
    const painted = [...colours(result.current.pattern)];
    act(() =>
      result.current.setShape("ring", undefined, { light: "L", from: { arrangement: "strip" }, to: { arrangement: "ring" } }),
    );

    // Two presses, back to back, each held at its light write.
    act(() => {
      result.current.undo();
      result.current.undo();
    });
    await act(async () => {
      landers.forEach((l) => l());
      await drain();
    });

    expect(result.current.builtOn.arrangement).toBe("strip");
    expect(colours(result.current.pattern)).toEqual(before);
    expect(colours(result.current.pattern)).not.toEqual(painted);
  });

  it("H (hook gate): a drag of many motion ticks is one undo entry", () => {
    const { result } = editor();
    act(() => result.current.beginMotionDrag());
    for (let k = 1; k <= 15; k++) {
      act(() =>
        result.current.setMotion({
          type: "spin",
          turns_per_s: Number((0.25 + k * 0.05).toFixed(2)),
        } as Pattern["motion"]),
      );
    }
    act(() => result.current.endMotionDrag());
    expect(result.current.motion).toEqual({ type: "spin", turns_per_s: 1 });

    act(() => result.current.undo());
    expect(result.current.motion).toEqual({ type: "none" });
    expect(result.current.canUndo).toBe(false);
  });

  it("N3: undo does not overwrite a change the owner made to the light in Devices", async () => {
    let current: Arrangement = "strip";
    const write = vi.fn(async () => {});
    const skipped = vi.fn();
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), {
        onDraft: () => {},
        onLightWrite: write,
        getLight: () => ({ arrangement: current }),
        onLightSkipped: skipped,
      }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    // Devices changed the light back to a ring after this editor made it a strip.
    current = "ring";
    await act(async () => {
      result.current.undo();
      await drain();
    });

    expect(write).not.toHaveBeenCalled();
    expect(skipped).toHaveBeenCalledWith({ arrangement: "strip" }, { arrangement: "ring" });
    // The step and the shape stay, so the note row can name the conflict.
    expect(result.current.builtOn.arrangement).toBe("strip");
    expect(result.current.canUndo).toBe(true);
  });

  it("N6: undoing a ring-to-strip change restores the gradient's wrap", () => {
    const { result } = editor();
    act(() => result.current.setTool("gradient"));
    expect(result.current.gradient!.wrap).toBe(true);
    act(() => result.current.setShape("strip"));
    expect(result.current.gradient!.wrap).toBe(false);
    act(() => result.current.undo());
    expect(result.current.builtOn.arrangement).toBe("ring");
    expect(result.current.gradient!.wrap).toBe(true);
  });

  it("C: undoing a motion change never writes a light", async () => {
    const write = vi.fn(async () => {});
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    act(() =>
      result.current.setMotion({ type: "spin", turns_per_s: 0.25 } as Pattern["motion"]),
    );
    await act(async () => {
      result.current.undo();
      await drain();
    });
    expect(write).not.toHaveBeenCalled();
    expect(result.current.motion).toEqual({ type: "none" });
  });

  it("D: a new edit after undoing a shape change clears the redo stack", async () => {
    const write = vi.fn(async () => {});
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    await act(async () => {
      result.current.undo();
      await drain();
    });
    expect(result.current.canRedo).toBe(true);
    act(() => result.current.stroke([1]));
    expect(result.current.canRedo).toBe(false);
  });

  it("P5: unmounting during the undo's light write sends no draft afterwards", async () => {
    let land: () => void = () => {};
    const draft = vi.fn();
    const write = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          land = resolve;
        }),
    );
    const { result, unmount } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: draft, onLightWrite: write }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    act(() => {
      result.current.undo();
    });
    unmount();
    expect(draft).not.toHaveBeenCalled();
    await act(async () => {
      land();
      await drain();
    });
    expect(draft).not.toHaveBeenCalled();
  });

  it("F: three shape changes and three undos keep the light and the pattern in step", async () => {
    const write = vi.fn(async () => {});
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    act(() =>
      result.current.setShape("ring", undefined, { light: "L", from: { arrangement: "strip" }, to: { arrangement: "ring" } }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "L", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    expect(result.current.builtOn.arrangement).toBe("strip");

    for (const arrangement of ["ring", "strip", "ring"] as const) {
      await act(async () => {
        result.current.undo();
        await drain();
      });
      expect(write).toHaveBeenLastCalledWith("L", { arrangement });
      expect(result.current.builtOn.arrangement).toBe(arrangement);
    }
  });

  it("A-189: an edit during an LED-order undo's write puts the light back, so the step can be retried", async () => {
    // The light as the owner sees it: the write lands on it when the held promise resolves.
    const current = { first_led: 1 };
    const landers: Array<() => void> = [];
    let hold = true;
    const write = vi.fn((_id: string, fields: { first_led?: number }) => {
      Object.assign(current, fields);
      if (!hold) return Promise.resolve();
      return new Promise<void>((resolve) => {
        landers.push(resolve);
      });
    });
    const skipped = vi.fn();
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), {
        onDraft: () => {},
        onLightWrite: write,
        getLight: () => ({ ...current }),
        onLightSkipped: skipped,
      }),
    );
    // The LED-order change already wrote the light to first_led 1 and entered the history (#740).
    act(() => result.current.recordLight({ light: "L", from: { first_led: 0 }, to: { first_led: 1 } }, "first LED"));

    // Undo writes the light back to 0; a stroke lands while that write is in flight.
    act(() => {
      result.current.undo();
    });
    act(() => {
      result.current.stroke([1]);
    });
    hold = false;
    await act(async () => {
      landers.forEach((l) => l());
      await drain();
    });

    // The abandoned undo left the light at 0; the put-back returns it to the step's `to` end (1),
    // which is what a later Undo of this step expects to find on the light.
    expect(write).toHaveBeenLastCalledWith("L", { first_led: 1 });
    expect(current.first_led).toBe(1);

    // Retry: undo the stroke, then the LED-order step writes 0 and is not skipped as changed elsewhere.
    await act(async () => {
      result.current.undo();
      await drain();
      result.current.undo();
      await drain();
    });
    expect(write).toHaveBeenLastCalledWith("L", { first_led: 0 });
    expect(current.first_led).toBe(0);
    expect(skipped).not.toHaveBeenCalled();
    expect(result.current.canUndo).toBe(false);
  });

  it("A-189 review: the put-back compares with the write's answer, not the last rendered light", async () => {
    // The daemon's light (`current`) takes the write at once; the copy the editor renders
    // (`rendered`, what getLight reads on the page) only catches up a render later.
    const current = { first_led: 1 };
    const rendered = { first_led: 1 };
    const landers: Array<() => void> = [];
    let hold = true;
    const write = vi.fn((_id: string, fields: { first_led?: number }) => {
      Object.assign(current, fields);
      if (!hold) return Promise.resolve();
      return new Promise<void>((resolve) => {
        landers.push(resolve);
      });
    });
    const skipped = vi.fn();
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), {
        onDraft: () => {},
        onLightWrite: write,
        getLight: () => ({ ...rendered }),
        onLightSkipped: skipped,
      }),
    );
    act(() => result.current.recordLight({ light: "L", from: { first_led: 0 }, to: { first_led: 1 } }, "first LED"));

    // Undo writes the light back to 0; a stroke lands while that write is in flight. When the
    // write lands, the rendered copy still says 1: the put-back must not take that for a
    // change made elsewhere.
    act(() => {
      result.current.undo();
    });
    act(() => {
      result.current.stroke([1]);
    });
    hold = false;
    await act(async () => {
      landers.forEach((l) => l());
      await drain();
    });
    expect(rendered.first_led).toBe(1);
    expect(write).toHaveBeenLastCalledWith("L", { first_led: 1 });
    expect(current.first_led).toBe(1);
    expect(skipped).not.toHaveBeenCalled();

    // The later render catches up, and the retry undoes the stroke, then the LED-order step.
    rendered.first_led = current.first_led;
    await act(async () => {
      result.current.undo();
      await drain();
      result.current.undo();
      await drain();
    });
    expect(write).toHaveBeenLastCalledWith("L", { first_led: 0 });
    expect(current.first_led).toBe(0);
    expect(skipped).not.toHaveBeenCalled();
    expect(result.current.canUndo).toBe(false);
  });

  it("A-189: an edit during an LED-order redo's write puts the light back to the pattern's end", async () => {
    const current = { first_led: 1 };
    const landers: Array<() => void> = [];
    let hold = false;
    const write = vi.fn((_id: string, fields: { first_led?: number }) => {
      Object.assign(current, fields);
      if (!hold) return Promise.resolve();
      return new Promise<void>((resolve) => {
        landers.push(resolve);
      });
    });
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), {
        onDraft: () => {},
        onLightWrite: write,
        getLight: () => ({ ...current }),
      }),
    );
    act(() => result.current.recordLight({ light: "L", from: { first_led: 0 }, to: { first_led: 1 } }, "first LED"));
    await act(async () => {
      result.current.undo();
      await drain();
    });
    expect(current.first_led).toBe(0);

    // Redo writes the light to 1; a stroke lands while that write is in flight.
    hold = true;
    act(() => {
      result.current.redo();
    });
    act(() => {
      result.current.stroke([1]);
    });
    hold = false;
    await act(async () => {
      landers.forEach((l) => l());
      await drain();
    });

    // The pattern kept the stroke's document (light end 0); the put-back returns the light there.
    expect(write).toHaveBeenLastCalledWith("L", { first_led: 0 });
    expect(current.first_led).toBe(0);
  });

  it("round 2: another window's change after the undo's write landed is left alone by the put-back", async () => {
    // The daemon's light (`current`) and the rendered copy both take this window's undo write
    // (first_led 0) and the answer it returned. Another window then sets 5 before the put-back
    // decides, and the refresh after our write renders that 5: the newest known light is 5, not
    // the 0 our write left, so the put-back must not write over it.
    const current = { first_led: 1 };
    const rendered = { first_led: 1 };
    const landers: Array<() => void> = [];
    let hold = true;
    const write = vi.fn((_id: string, fields: { first_led?: number }) => {
      Object.assign(current, fields);
      const answered = { ...current };
      if (!hold) return Promise.resolve(answered);
      return new Promise<{ first_led?: number }>((resolve) => {
        landers.push(() => resolve(answered));
      });
    });
    const skipped = vi.fn();
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), {
        onDraft: () => {},
        onLightWrite: write,
        getLight: () => ({ ...rendered }),
        onLightSkipped: skipped,
      }),
    );
    act(() => result.current.recordLight({ light: "L", from: { first_led: 0 }, to: { first_led: 1 } }, "first LED"));

    act(() => {
      result.current.undo();
    });
    act(() => {
      result.current.stroke([1]);
    });
    hold = false;
    await act(async () => {
      landers.forEach((l) => l());
      // Our write landed (answer 0); another window sets 5, and the refresh renders it.
      current.first_led = 5;
      rendered.first_led = 5;
      await drain();
    });

    // The only write was the undo's own; the other window's 5 stays.
    expect(write).toHaveBeenCalledTimes(1);
    expect(write).toHaveBeenLastCalledWith("L", { first_led: 0 });
    expect(current.first_led).toBe(5);
    expect(skipped).toHaveBeenCalledWith({ first_led: 0 }, { first_led: 5 });
  });

  it("round 2: another window's change after a redo's write landed is left alone by the put-back", async () => {
    const current = { first_led: 1 };
    const rendered = { first_led: 1 };
    const landers: Array<() => void> = [];
    let hold = false;
    const write = vi.fn((_id: string, fields: { first_led?: number }) => {
      Object.assign(current, fields);
      const answered = { ...current };
      if (!hold) return Promise.resolve(answered);
      return new Promise<{ first_led?: number }>((resolve) => {
        landers.push(() => resolve(answered));
      });
    });
    const skipped = vi.fn();
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), {
        onDraft: () => {},
        onLightWrite: write,
        getLight: () => ({ ...rendered }),
        onLightSkipped: skipped,
      }),
    );
    act(() => result.current.recordLight({ light: "L", from: { first_led: 0 }, to: { first_led: 1 } }, "first LED"));
    await act(async () => {
      result.current.undo();
      await drain();
    });
    rendered.first_led = current.first_led;
    expect(current.first_led).toBe(0);

    // Redo writes the light to 1; a stroke lands while that write is in flight.
    hold = true;
    act(() => {
      result.current.redo();
    });
    act(() => {
      result.current.stroke([1]);
    });
    hold = false;
    await act(async () => {
      landers.forEach((l) => l());
      // Our write landed (answer 1); another window sets 5, and the refresh renders it.
      current.first_led = 5;
      rendered.first_led = 5;
      await drain();
    });

    expect(write).toHaveBeenLastCalledWith("L", { first_led: 1 });
    expect(current.first_led).toBe(5);
    expect(skipped).toHaveBeenCalledWith({ first_led: 1 }, { first_led: 5 });
  });
});
