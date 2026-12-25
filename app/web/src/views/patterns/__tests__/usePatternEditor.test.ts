import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { usePatternEditor } from "@/views/patterns/usePatternEditor";
import type { Pattern } from "@/proto/Pattern";

// The editor's state, without a DOM: the tools, the colour field, the history and the document
// the draft sends. The clock is a stubbed rAF, so nothing waits.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OFF = "#000000";
const RED = "#ff2d55";
const GREEN = "#00c46a";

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

describe("the pattern editor's state", () => {
  it("paint sets the dot to the colour and off sets it to black", () => {
    const { result } = editor();
    act(() => result.current.setColour(GREEN));
    act(() => result.current.setTool("paint"));
    act(() => result.current.stroke([3, 4]));
    expect(colours(result.current.pattern)[3]).toBe(GREEN);
    expect(colours(result.current.pattern)[4]).toBe(GREEN);
    // The rest of the device is untouched.
    expect(colours(result.current.pattern)[5]).toBe(OFF);

    act(() => result.current.setTool("off"));
    act(() => result.current.stroke([3]));
    expect(colours(result.current.pattern)[3]).toBe(OFF);
    expect(colours(result.current.pattern)[4]).toBe(GREEN);
  });

  it("pick takes the colour of a dot into the colour field", () => {
    const { result } = editor(ring({ 0: RED }));
    act(() => result.current.setTool("pick"));
    act(() => result.current.stroke([0]));
    expect(result.current.colour).toBe(RED);
    // Picking reads the device; it never paints it.
    expect(colours(result.current.pattern)[0]).toBe(RED);
    expect(result.current.canUndo).toBe(false);
  });

  it("fill all sets every dot", () => {
    const { result } = editor(ring({ 0: RED }));
    act(() => result.current.setColour(GREEN));
    act(() => result.current.fillAll());
    expect(colours(result.current.pattern)).toEqual(Array(12).fill(GREEN));
  });

  it("undo and redo restore the exact colours", () => {
    const { result } = editor();
    const start = [...colours(result.current.pattern)];
    expect(result.current.canUndo).toBe(false);
    expect(result.current.canRedo).toBe(false);

    act(() => result.current.setColour(RED));
    act(() => {
      result.current.beginStroke();
      result.current.stroke([0, 1, 2]);
      result.current.endStroke();
    });
    const painted = [...colours(result.current.pattern)];
    expect(painted.slice(0, 3)).toEqual([RED, RED, RED]);
    expect(result.current.canUndo).toBe(true);

    act(() => result.current.undo());
    expect(colours(result.current.pattern)).toEqual(start);
    expect(result.current.canRedo).toBe(true);

    act(() => result.current.redo());
    expect(colours(result.current.pattern)).toEqual(painted);
    expect(result.current.canRedo).toBe(false);

    // A stroke made after an undo throws the redo away, as an editor does.
    act(() => result.current.undo());
    act(() => result.current.fillAll());
    expect(result.current.canRedo).toBe(false);
    expect(colours(result.current.pattern)).toEqual(Array(12).fill(RED));
  });

  it("seeds the Gradient tool from colours already painted without replacing them (#481)", () => {
    const painted = ring({ 0: RED, 2: GREEN, 4: "#0000ff", 6: "#ffffff", 8: RED, 10: GREEN });
    const { result } = editor(painted);
    const before = [...colours(result.current.pattern)];
    act(() => result.current.setTool("gradient"));
    expect(colours(result.current.pattern)).toEqual(before);
    const onRing = new Set(before.map((c) => c.toLowerCase()));
    expect(result.current.gradient!.stops.length).toBeGreaterThanOrEqual(2);
    expect(result.current.gradient!.stops.every((s) => onRing.has(s.colour.toLowerCase()))).toBe(true);
  });

  it("undoes and redoes a shape change, not just a colour stroke (#481)", () => {
    const { result } = editor(ring({ 0: RED }));
    expect(result.current.builtOn.arrangement).toBe("ring");
    act(() => result.current.setShape("strip"));
    expect(result.current.builtOn.arrangement).toBe("strip");
    expect(result.current.canUndo).toBe(true);
    act(() => result.current.undo());
    expect(result.current.builtOn.arrangement).toBe("ring");
    act(() => result.current.redo());
    expect(result.current.builtOn.arrangement).toBe("strip");
  });

  it("undoes a motion change (#481)", () => {
    const { result } = editor(ring({ 0: RED }));
    const spin = { type: "spin", turns_per_s: 0.25 } as Pattern["motion"];
    act(() => result.current.setMotion(spin));
    expect(result.current.motion).toEqual(spin);
    act(() => result.current.undo());
    expect(result.current.motion).toEqual({ type: "none" });
  });

  it("writes the light a shape change touched back on undo, and forward on redo (#481)", async () => {
    const write = vi.fn(async () => {});
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "fake:a#z0", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    expect(result.current.builtOn.arrangement).toBe("strip");
    await act(async () => {
      result.current.undo();
      await Promise.resolve();
    });
    expect(write).toHaveBeenLastCalledWith("fake:a#z0", { arrangement: "ring" });
    expect(result.current.builtOn.arrangement).toBe("ring");
    await act(async () => {
      result.current.redo();
      await Promise.resolve();
    });
    expect(write).toHaveBeenLastCalledWith("fake:a#z0", { arrangement: "strip" });
    expect(result.current.builtOn.arrangement).toBe("strip");
  });

  it("keeps the history step when the light will not change (#481)", async () => {
    const write = vi.fn(async () => {});
    const { result } = renderHook(() =>
      usePatternEditor(ring({ 0: RED }), { onDraft: () => {}, onLightWrite: write }),
    );
    act(() =>
      result.current.setShape("strip", undefined, { light: "fake:a#z0", from: { arrangement: "ring" }, to: { arrangement: "strip" } }),
    );
    write.mockRejectedValueOnce(new Error("the light file could not be saved"));
    await act(async () => {
      result.current.undo();
      await Promise.resolve();
    });
    expect(result.current.builtOn.arrangement).toBe("strip");
    expect(result.current.canUndo).toBe(true);
    expect(result.current.canRedo).toBe(false);
  });

  it("one gradient colour drag is one undo step, not one per tick (#916 A-190)", () => {
    const painted = ring({ 0: RED, 2: GREEN, 4: "#0000ff", 6: "#ffffff", 8: RED, 10: GREEN });
    const { result } = editor(painted);
    const before = [...colours(result.current.pattern)];
    act(() => result.current.setTool("gradient"));

    // A drag in the colour picker: many continuous ticks, then the picker closes (the commit).
    for (const tick of ["#112233", "#445566", "#778899", "#aabbcc"]) {
      act(() => result.current.setColour(tick));
    }
    act(() => result.current.endColourDrag());
    const dragged = [...colours(result.current.pattern)];
    expect(dragged).not.toEqual(before);

    // One Undo takes back the whole drag, and nothing is left behind it.
    act(() => result.current.undo());
    expect(colours(result.current.pattern)).toEqual(before);
    expect(result.current.canUndo).toBe(false);

    act(() => result.current.redo());
    expect(colours(result.current.pattern)).toEqual(dragged);
  });

  it("a discrete colour pick still records exactly one step (#916 A-190)", () => {
    const painted = ring({ 0: RED, 2: GREEN, 4: "#0000ff", 6: "#ffffff", 8: RED, 10: GREEN });
    const { result } = editor(painted);
    const before = [...colours(result.current.pattern)];
    act(() => result.current.setTool("gradient"));
    act(() => result.current.setColour("#123456"));
    act(() => result.current.endColourDrag());
    expect(colours(result.current.pattern)).not.toEqual(before);

    act(() => result.current.undo());
    expect(colours(result.current.pattern)).toEqual(before);
    expect(result.current.canUndo).toBe(false);
  });

  it("Escape back-out leaves no step, and the next drag undoes to the backed-out colours (#916 A-190)", () => {
    const painted = ring({ 0: RED, 2: GREEN, 4: "#0000ff", 6: "#ffffff", 8: RED, 10: GREEN });
    const { result } = editor(painted);
    act(() => result.current.setTool("gradient"));
    const opened = result.current.gradient!.stops[result.current.gradient!.selected]!.colour;

    // Drag away, then Escape: the picker puts the stop's opening colour back and commits nothing.
    act(() => result.current.setColour("#112233"));
    act(() => result.current.setColour("#445566"));
    act(() => result.current.setColour(opened));
    const restored = [...colours(result.current.pattern)];
    expect(result.current.canUndo).toBe(false);

    // The next drag is its own step: one Undo returns to the backed-out colours, no further.
    act(() => result.current.setColour("#778899"));
    act(() => result.current.setColour("#99aabb"));
    act(() => result.current.endColourDrag());
    expect(colours(result.current.pattern)).not.toEqual(restored);
    act(() => result.current.undo());
    expect(colours(result.current.pattern)).toEqual(restored);
    expect(result.current.canUndo).toBe(false);
  });

  it("undoing a colour drag puts the gradient stops back, so a later stop move cannot resurrect it (#916 review)", () => {
    const painted = ring({ 0: RED, 2: GREEN, 4: "#0000ff", 6: "#ffffff", 8: RED, 10: GREEN });
    const { result } = editor(painted);
    const before = [...colours(result.current.pattern)];
    act(() => result.current.setTool("gradient"));
    const stopBefore = result.current.gradient!.stops[result.current.gradient!.selected]!.colour;

    act(() => result.current.setColour("#112233"));
    act(() => result.current.endColourDrag());
    const dragged = [...colours(result.current.pattern)];
    expect(result.current.gradient!.stops[result.current.gradient!.selected]!.colour).toBe("#112233");

    // Undo restores the frames and the stops the drag started from.
    act(() => result.current.undo());
    expect(colours(result.current.pattern)).toEqual(before);
    expect(result.current.gradient!.stops[result.current.gradient!.selected]!.colour).toBe(stopBefore);

    // A later stop move blends from the restored stops, not the undone drag's colour.
    const selected = result.current.gradient!.selected;
    const at = result.current.gradient!.stops[selected]!.at;
    act(() => result.current.moveStop(selected, at === 0.5 ? 0.25 : at + (at < 0.5 ? 0.25 : -0.25)));
    expect(colours(result.current.pattern)).not.toEqual(dragged);
    expect(result.current.gradient!.stops[selected]!.colour).toBe(stopBefore);
  });

  it("restoring gradient stops clamps the selected stop to them (#916 round 2)", () => {
    const { result } = editor(ring());
    act(() => result.current.setTool("gradient"));
    const seeded = result.current.gradient!.stops.length;
    expect(seeded).toBe(3);

    // Adding a stop selects it: the selection is past the seeded stops.
    act(() => result.current.addStop());
    expect(result.current.gradient!.stops.length).toBe(seeded + 1);
    expect(result.current.gradient!.selected).toBe(seeded);

    // Undoing the add restores the seeded stops; the selection must come back inside them.
    act(() => result.current.undo());
    expect(result.current.gradient!.stops.length).toBe(seeded);
    expect(result.current.gradient!.selected).toBeLessThan(seeded);
    expect(result.current.gradient!.stops[result.current.gradient!.selected]).toBeDefined();
  });
});
