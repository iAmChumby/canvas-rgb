import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// Duplicating a scene twice must give the second copy its own name, as saved presets do.

const { sceneRef } = vi.hoisted(() => ({ sceneRef: { current: null as unknown } }));
vi.mock("@/views/scenes/useScene", () => ({ useScene: () => sceneRef.current }));
vi.mock("@/views/scenes/useLightFeed", () => ({ useLightFeed: () => () => null, onLightFrame: () => () => {} }));
vi.mock("next/navigation", () => ({
  usePathname: () => "/",
  useRouter: () => ({ push: () => {}, replace: () => {}, prefetch: () => {} }),
}));
vi.mock("next/link", () => ({
  default: ({ href, children }: { href: string; children?: React.ReactNode }) => <a href={href}>{children}</a>,
}));
const { api } = vi.hoisted(() => ({
  api: {
    effect: vi.fn(async () => ({ schema: { properties: [], presets: [] }, favorite: false, user_presets: [], props: {} })),
    createPreset: vi.fn(),
    activateEffect: vi.fn(),
    completeOnboarding: vi.fn(),
    status: vi.fn(),
    stacks: vi.fn(async () => ({ stacks: [] })),
    lights: { flash: vi.fn(), list: vi.fn(), patch: vi.fn() },
    unknownDevices: vi.fn(async () => ({ devices: [], other: [] })),
  },
}));
vi.mock("@/lib/endpoints", () => ({ api }));
const { chainSetup } = vi.hoisted(() => ({ chainSetup: { request: vi.fn() } }));
vi.mock("@/views/chain/request", () => ({
  requestChainSetup: chainSetup.request,
  useChainSetupVisit: () => 0,
  chainSetupRequest: () => null,
  consumeChainSetupRequest: () => {},
}));

import { patchSnap } from "@/lib/store";
import { DEMO_LIGHTS, DEMO_SCENES } from "@/lib/fixtures";
import { Rail } from "@/shell/Rail";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { ScenesView } from "@/views/scenes/ScenesView";
import type { Scene } from "@/proto/Scene";
import type { UseScene } from "@/views/scenes/useScene";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
});

beforeEach(() => {
  window.localStorage.clear();
  window.history.replaceState({}, "", "/");
  patchSnap({
    status: null,
    scenes: { active: "gaming", scenes: structuredClone(DEMO_SCENES.scenes), group_states: [] },
    scenesError: null,
    lights: structuredClone(DEMO_LIGHTS),
    lightsError: null,
    effects: [],
  });
});

afterEach(() => {
  cleanup();
});

describe("duplicating a scene", () => {
  /** Duplicates a scene of this name twice, and returns the names the copies asked for. */
  async function twoCopiesOf(sceneName: string): Promise<{ name: string; from: string }[]> {
    const created: { name: string; from: string }[] = [];
    const first = { ...structuredClone(DEMO_SCENES.scenes[0] as Scene), name: sceneName };
    const use = {
      scene: first,
      scenes: structuredClone(DEMO_SCENES.scenes),
      states: [],
      unassigned: [],
      edit: vi.fn(),
      setProps: vi.fn(),
      setBrightness: vi.fn(),
      setActive: vi.fn(),
      create: (name: string, from?: string) => {
        created.push({ name, from: from ?? "" });
        const id = `made-${created.length}`;
        use.scenes = [...use.scenes, { ...first, id, name }];
        return Promise.resolve<string | null>(id);
      },
      remove: vi.fn(async () => true),
      renameScene: vi.fn(),
      undo: vi.fn(),
      redo: vi.fn(),
      canUndo: false,
      canRedo: false,
      undoLabel: null,
      ownsHistory: true,
      undoStep: () => null,
      error: null,
    } as unknown as UseScene;
    sceneRef.current = use;
    render(
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <Rail pathname="/" />
        <ScenesView />
      </StripSlotsProvider>,
    );

    for (let i = 0; i < 2; i += 1) {
      fireEvent.click(screen.getByRole("button", { name: "More about this scene" }));
      fireEvent.click(screen.getByRole("button", { name: "Duplicate" }));
      await act(async () => {
        await Promise.resolve();
      });
    }

    return created;
  }

  it("a second copy of a scene is named 'X copy 2'", async () => {
    expect(await twoCopiesOf("Gaming")).toEqual([
      { name: "Gaming copy", from: "gaming" },
      { name: "Gaming copy 2", from: "gaming" },
    ]);
  });

  it("a second copy of a scene with the longest name still fits the 40 characters", async () => {
    const names = (await twoCopiesOf("N".repeat(40))).map((c) => c.name);
    expect(new Set(names).size).toBe(2);
    expect(names.map((n) => n.length <= 40)).toEqual([true, true]);
  });
});
