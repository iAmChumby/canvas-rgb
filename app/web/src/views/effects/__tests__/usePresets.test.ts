import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { api } = vi.hoisted(() => ({ api: { createPreset: vi.fn() } }));
vi.mock("@/lib/endpoints", () => ({ api }));

import { usePresets } from "@/views/effects/usePresets";
import type { Stack } from "@/proto/Stack";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function setup() {
  return renderHook(() =>
    usePresets({
      layers: [],
      schemas: {},
      schemasRef: { current: {} },
      base: { id: "stack:demo" } as Stack,
      presets: { builtIn: [], user: [] },
      setPresets: vi.fn(),
      setDraft: vi.fn(),
    }),
  );
}

describe("saving a preset in the builder", () => {
  it("Save with an empty name says why", async () => {
    const { result } = setup();
    // The naming field opens empty (BuilderSide sets ""), and so does a name never typed.
    await act(async () => {
      await result.current.savePreset();
    });
    expect(result.current.presetProblem).toBe("Give the preset a name.");
    expect(api.createPreset).not.toHaveBeenCalled();

    await act(async () => {
      result.current.setPresetName("   ");
      await result.current.savePreset();
    });
    expect(result.current.presetProblem).toBe("Give the preset a name.");
    expect(api.createPreset).not.toHaveBeenCalled();
  });
});
