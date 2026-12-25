import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { dismissNotifications, NotifyHost } from "@/components/Notify";
import { EffectsView } from "@/views/EffectsView";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { ApiFailure } from "@/lib/errors";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { Status } from "@/proto/Status";

// Issue #937: A-009 a saved stack deletes from its detail pane with the same confirm, Undo and
// refusal wording as an effect (#737): the question names the stack, the message after it offers
// Undo (which puts the stack document, its presets and its star back), and a stack a scene plays
// gets the daemon's refusal sentence with a Delete anyway that forces it.

const { api } = vi.hoisted(() => ({
  api: {
    effect: vi.fn(),
    patchEffectDefaults: vi.fn(),
    setFavorite: vi.fn(),
    createPreset: vi.fn(),
    stacks: vi.fn(),
    stack: vi.fn(),
    putStack: vi.fn(),
    deleteStack: vi.fn(),
    effectThumbnail: vi.fn(),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/store")>()),
  refreshAll: () => Promise.resolve(),
}));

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
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(() => {
  dismissNotifications();
  cleanup();
  vi.restoreAllMocks();
  window.history.replaceState({}, "", "/effects/");
});

const STACK_ID = "stack:Sunset Glow";
const STACK_NAME = "Sunset Glow";

const heldDoc = {
  id: STACK_ID,
  rev: 3,
  layers: [
    {
      name: "Glow",
      effect: "gradient",
      properties: { "l1.speed": 30 },
      sources: [],
      clip: { type: "all" },
      blend: "replace",
    },
  ],
};

function detailFor(id: string): EffectDetail {
  return {
    favorite: true,
    user_presets: [{ name: "Warm", props: { "l1.speed": 42 } }],
    props: {},
    schema: {
      id,
      name: STACK_NAME,
      description: "2 layers: Gradient, Aurora",
      needs: { screen: false, audio: false },
      properties: [
        { key: "l1.speed", label: "Glow · Speed", kind: { type: "number", min: 0, max: 100, step: 1, default: 30 } },
      ],
      presets: [],
    },
  } as unknown as EffectDetail;
}

const status = (active: string): Status =>
  ({
    active_effects: [active],
    active_scene: { id: "s", name: "Scene" },
  }) as unknown as Status;

function snap() {
  patchSnap({
    effects: [
      { id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
      { id: STACK_ID, name: STACK_NAME, description: "2 layers: Gradient, Aurora", needs: { screen: false, audio: false }, favorite: true, kind: "canvas" },
    ],
    effectsError: null,
    effectsFailed: [],
    patterns: [],
    patternsError: null,
    status: status(STACK_ID),
    scenes: {
      active: "s",
      scenes: [
        {
          id: "s",
          name: "Scene",
          rev: 1,
          groups: [
            { id: "g", name: "Everything", members: [], plays: { type: "off" }, mode: "flow_across", brightness: 100 },
          ],
        },
      ],
      group_states: [],
    },
    pending: [],
  });
}

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.effect.mockImplementation((id: string) => Promise.resolve(detailFor(id)));
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  api.patchEffectDefaults.mockResolvedValue(undefined);
  api.setFavorite.mockResolvedValue(undefined);
  api.createPreset.mockResolvedValue(undefined);
  api.stacks.mockResolvedValue({ stacks: [] });
  api.stack.mockResolvedValue({ stack: heldDoc, layers: [] });
  api.putStack.mockResolvedValue(heldDoc);
  api.deleteStack.mockResolvedValue({ ok: true, id: STACK_ID, presets_removed: 1, favorite_removed: true });
  snap();
});

function page() {
  return render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <StripSlot kind="actions" />
      <EffectsView />
      <NotifyHost />
    </StripSlotsProvider>,
  );
}

async function openStack() {
  page();
  await screen.findByRole("heading", { name: STACK_NAME });
}

describe("A-009: deleting a saved stack from its detail pane", () => {
  it("asks first, deletes, then Undo puts the stack, its preset and its star back", async () => {
    await openStack();

    fireEvent.click(await screen.findByRole("button", { name: "Delete stack" }));
    // The question names the stack and what goes with it, as the effect question does.
    expect(
      await screen.findByText(/Delete Sunset Glow\? It has 1 preset of yours/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Delete Sunset Glow|Delete stack/ }));
    await waitFor(() => expect(api.deleteStack).toHaveBeenCalledWith(STACK_ID, false));

    expect(await screen.findByText("Deleted Sunset Glow")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    await waitFor(() => expect(api.putStack).toHaveBeenCalledTimes(1));
    expect(api.putStack.mock.calls[0]?.[0]).toBe(STACK_ID);
    expect(api.putStack.mock.calls[0]?.[1]).toEqual(heldDoc);
    await waitFor(() => expect(api.setFavorite).toHaveBeenCalledWith(STACK_ID, { favorite: true }));
    await waitFor(() =>
      expect(api.createPreset).toHaveBeenCalledWith(STACK_ID, { name: "Warm", props: { "l1.speed": 42 } }),
    );
  });

  it("Keep it removes nothing", async () => {
    await openStack();
    fireEvent.click(await screen.findByRole("button", { name: "Delete stack" }));
    await screen.findByText(/Delete Sunset Glow\?/);
    fireEvent.click(screen.getByRole("button", { name: "Keep it" }));
    await waitFor(() => expect(screen.queryByText(/Delete Sunset Glow\?/)).toBeNull());
    expect(api.deleteStack).not.toHaveBeenCalled();
  });

  it("shows the daemon's refusal when a scene plays the stack, and Delete anyway forces it", async () => {
    api.deleteStack.mockRejectedValueOnce(
      new ApiFailure(
        409,
        "conflict",
        "stack:Sunset Glow is played by a group of Evening; delete it with ?force=true and that group will go dark",
      ),
    );
    await openStack();

    fireEvent.click(await screen.findByRole("button", { name: "Delete stack" }));
    await screen.findByText(/Delete Sunset Glow\?/);
    fireEvent.click(screen.getByRole("button", { name: /Delete Sunset Glow|Delete stack/ }));

    // The daemon's own sentence, naming the scene, beside the forced key.
    expect(await screen.findByText(/played by a group of Evening/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Delete anyway" }));
    await waitFor(() => expect(api.deleteStack).toHaveBeenCalledWith(STACK_ID, true));
  });
});
