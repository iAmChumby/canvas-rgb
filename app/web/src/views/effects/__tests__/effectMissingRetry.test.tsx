import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { Stack } from "@/proto/Stack";
import type { StackLayer } from "@/proto/StackLayer";
import { DraftMirror } from "@/views/effects/draftMirror";
import { useMaskDrop } from "@/views/effects/useMaskDrop";
import { useStackEdits } from "@/views/effects/useStackEdits";
import { useStackLoad } from "@/views/effects/useStackLoad";

// A-127 (#921): one failed read of an effect must not brand it missing for the whole builder
// session. Only a 404 means the effect is gone; any other failure (503, unreachable, a plain
// error) leaves the schema unknown, so the next load, choice or service return asks again.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const schema = { id: "aurora", name: "Aurora", properties: [] } as unknown as PropertySchema;

const detail = { schema, props: {}, user_presets: [], favorite: false };

const summary = (id: string): EffectSummary =>
  ({
    id,
    name: id,
    description: "",
    needs: { inputs: [] },
    favorite: false,
    kind: "canvas",
  }) as unknown as EffectSummary;

const layer = (over: Partial<StackLayer> = {}): StackLayer =>
  ({
    id: "l1",
    name: "Layer",
    effect: "solid",
    props: {},
    area: { kind: "canvas" },
    blend: "screen",
    opacity: 80,
    visible: true,
    ...over,
  }) as StackLayer;

/** A setSchemas that applies each updater to a record the test can read. */
function schemaStore() {
  let schemas: Record<string, PropertySchema | null> = {};
  const setSchemas = vi.fn((update: (current: Record<string, PropertySchema | null>) => Record<string, PropertySchema | null>) => {
    schemas = update(schemas);
  });
  return { setSchemas, get: () => schemas };
}

describe("loading a stack (useStackLoad)", () => {
  const stack = { id: "stack:Test", rev: 1, layers: [layer({ effect: "aurora" })] } as unknown as Stack;

  function renderLoad() {
    vi.spyOn(api, "stack").mockResolvedValue({ stack, layers: [] } as never);
    vi.spyOn(api, "stacks").mockResolvedValue({ stacks: [] } as never);
    // Stable refs, as StackBuilder passes: an inline object would be a new ref every render.
    const mountedRef = { current: false };
    const areaDraggingRef = { current: false };
    return renderHook(() =>
      useStackLoad({
        initialName: "Test",
        isNew: false,
        mountedRef,
        areaDraggingRef,
        resetDraft: vi.fn(),
        pick: vi.fn(),
      }),
    );
  }

  // loadPresets reads the stack's own detail through the same route, so count only the layer's.
  const auroraCalls = (spy: { mock: { calls: unknown[][] } }) =>
    spy.mock.calls.filter((call) => call[0] === "aurora").length;

  it("leaves a transiently failed schema unknown, and the next load asks again", async () => {
    const effectSpy = vi
      .spyOn(api, "effect")
      .mockRejectedValueOnce(new ApiFailure(503, "busy", "canvas-rgb is busy"))
      .mockResolvedValue(detail as never);
    const { result } = renderLoad();
    await waitFor(() => expect(result.current.phase).toBe("ready"));
    await waitFor(() => expect(auroraCalls(effectSpy)).toBe(1));
    expect(result.current.schemas["aurora"]).toBeUndefined();

    act(() => result.current.loadDetails(stack));
    await waitFor(() => expect(result.current.schemas["aurora"]).toEqual(schema));
    expect(auroraCalls(effectSpy)).toBe(2);
  });

  it("marks only a 404 as missing, and never asks again", async () => {
    const effectSpy = vi
      .spyOn(api, "effect")
      .mockRejectedValue(new ApiFailure(404, "not_found", "no such effect"));
    const { result } = renderLoad();
    await waitFor(() => expect(result.current.phase).toBe("ready"));
    await waitFor(() => expect(result.current.schemas["aurora"]).toBeNull());
    expect(auroraCalls(effectSpy)).toBe(1);

    act(() => result.current.loadDetails(stack));
    expect(auroraCalls(effectSpy)).toBe(1);
  });
});

describe("choosing an effect (useStackEdits)", () => {
  function renderEdits() {
    const draft = { id: "stack:Test", rev: 1, layers: [layer()] } as unknown as Stack;
    const store = schemaStore();
    const hook = renderHook(() =>
      useStackEdits({
        draft,
        picked: "l1",
        canvas: null,
        effects: [summary("solid"), summary("aurora")],
        draftRef: new DraftMirror(draft),
        mounted: { current: true },
        historyMoves: { current: 0 },
        setDraft: vi.fn(() => 1) as never,
        pick: vi.fn(),
        setSchemas: store.setSchemas as never,
      }),
    );
    return { ...hook, store };
  }

  it("does not brand the chosen effect missing after a transient failure", async () => {
    const effectSpy = vi
      .spyOn(api, "effect")
      .mockRejectedValueOnce(new ApiFailure(503, "busy", "canvas-rgb is busy"))
      .mockResolvedValue(detail as never);
    const { result, store } = renderEdits();
    await act(async () => {
      await result.current.chooseEffect("l1", "aurora");
    });
    expect(store.get()["aurora"]).toBeUndefined();

    await act(async () => {
      await result.current.chooseEffect("l1", "aurora");
    });
    expect(store.get()["aurora"]).toEqual(schema);
    expect(effectSpy).toHaveBeenCalledTimes(2);
  });

  it("marks the chosen effect missing only on a 404", async () => {
    vi.spyOn(api, "effect").mockRejectedValue(new ApiFailure(404, "not_found", "no such effect"));
    const { result, store } = renderEdits();
    await act(async () => {
      await result.current.chooseEffect("l1", "aurora");
    });
    expect(store.get()["aurora"]).toBeNull();
  });
});

describe("dropping a mask (useMaskDrop)", () => {
  function renderMask() {
    const draft = { id: "stack:Test", rev: 1, layers: [layer()] } as unknown as Stack;
    const store = schemaStore();
    const hook = renderHook(() =>
      useMaskDrop({
        draft,
        draftRef: { current: draft },
        effects: [summary("solid"), summary("aurora")],
        mounted: { current: true },
        historyMoves: { current: 0 },
        maskProblem: null,
        setMaskProblem: vi.fn(),
        setDraft: vi.fn() as never,
        setSchemas: store.setSchemas as never,
        setAnnounce: vi.fn(),
      }),
    );
    return { ...hook, store };
  }

  it("does not brand the mask effect missing after a transient failure", async () => {
    const effectSpy = vi
      .spyOn(api, "effect")
      .mockRejectedValueOnce(new ApiFailure(503, "busy", "canvas-rgb is busy"))
      .mockResolvedValue(detail as never);
    const { result, store } = renderMask();
    await act(async () => {
      await result.current.applyMask("l1", "aurora");
    });
    expect(store.get()["aurora"]).toBeUndefined();

    await act(async () => {
      await result.current.applyMask("l1", "aurora");
    });
    expect(store.get()["aurora"]).toEqual(schema);
    expect(effectSpy).toHaveBeenCalledTimes(2);
  });

  it("marks the mask effect missing only on a 404", async () => {
    vi.spyOn(api, "effect").mockRejectedValue(new ApiFailure(404, "not_found", "no such effect"));
    const { result, store } = renderMask();
    await act(async () => {
      await result.current.applyMask("l1", "aurora");
    });
    expect(store.get()["aurora"]).toBeNull();
  });
});
