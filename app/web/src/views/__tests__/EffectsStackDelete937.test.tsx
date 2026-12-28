import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { dismissNotifications, NotifyHost } from "@/components/Notify";
import { EffectsView } from "@/views/EffectsView";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { ApiFailure } from "@/lib/errors";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { Pattern } from "@/proto/Pattern";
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
    deletePattern: vi.fn(),
    pattern: vi.fn(),
    putPattern: vi.fn(),
    deleteEffect: vi.fn(),
    effectSource: vi.fn(),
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
      name:
        id === "aurora"
          ? "Aurora"
          : id === STACK_ID
            ? STACK_NAME
            : id.startsWith("stack:")
              ? id.slice("stack:".length)
              : id.startsWith("pattern:")
                ? id.slice("pattern:".length)
                : id.startsWith("html:")
                  ? id.slice("html:".length)
                  : id,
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
  // A deleted document reads as gone, as the daemon answers.
  api.deleteStack.mockImplementation(async () => {
    api.stack.mockRejectedValue(new ApiFailure(404, "not_found", "it is gone"));
    return { ok: true, id: STACK_ID, presets_removed: 1, favorite_removed: true };
  });
  api.deletePattern.mockResolvedValue({ ok: true, id: "pattern:Intake", favorite_removed: false });
  api.pattern.mockResolvedValue(PATTERN_DOC);
  api.putPattern.mockResolvedValue(PATTERN_DOC);
  api.deleteEffect.mockResolvedValue({ ok: true, id: "html:Storm" });
  api.effectSource.mockResolvedValue({ file_name: "Storm.html", source: "<html></html>" });
  snap();
});

// Rows and a snap where the active scene plays `playingId`: the library and the status say
// what the refresh after a delete would say, while the scene still names the deleted effect.
const AURORA_ROW: EffectSummary = { id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" };
const STACK_ROW: EffectSummary = { id: STACK_ID, name: STACK_NAME, description: "2 layers: Gradient, Aurora", needs: { screen: false, audio: false }, favorite: true, kind: "canvas" };
const PATTERN_ROW: EffectSummary = { id: "pattern:Intake", name: "Intake", description: "Pattern, strip of 12", needs: { screen: false, audio: false }, favorite: false, kind: "pattern", built_on: { led_count: 12, arrangement: "strip" } };
const PATTERN_DOC: Pattern = {
  id: "pattern:Intake",
  built_on: { led_count: 12, arrangement: "strip" },
  frames: [{ colors: Array(12).fill("#ff5a40"), hold: 0 }],
  motion: { type: "none" },
};
const HTML_ROW: EffectSummary = { id: "html:Storm", name: "Storm", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" };

function snapPlaying(playingId: string, rows: EffectSummary[], patterns: Pattern[] = []) {
  patchSnap({
    effects: rows,
    effectsError: null,
    effectsFailed: [],
    patterns,
    patternsError: null,
    status: status(playingId),
    scenes: {
      active: "s",
      scenes: [
        {
          id: "s",
          name: "Scene",
          rev: 1,
          groups: [
            { id: "g", name: "Everything", members: [], plays: { type: "effect", effect: playingId, props: {} }, mode: "flow_across", brightness: 100 },
          ],
        },
      ],
      group_states: [],
    },
    pending: [],
  });
}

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

  it("an Undo leaves a stack saved under the same name since then", async () => {
    await openStack();
    fireEvent.click(await screen.findByRole("button", { name: "Delete stack" }));
    await screen.findByText(/Delete Sunset Glow\?/);
    fireEvent.click(screen.getByRole("button", { name: /Delete Sunset Glow|Delete stack/ }));
    await screen.findByText("Deleted Sunset Glow");

    // Another window saved a new one meanwhile.
    api.stack.mockResolvedValue({ stack: { ...heldDoc, layers: [] }, layers: [] });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText(/There is a new Sunset Glow now/)).toBeTruthy();
    expect(api.putStack).not.toHaveBeenCalled();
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
        "Sunset Glow plays in Evening. Delete it anyway and the groups that play it go dark.",
      ),
    );
    await openStack();

    fireEvent.click(await screen.findByRole("button", { name: "Delete stack" }));
    await screen.findByText(/Delete Sunset Glow\?/);
    fireEvent.click(screen.getByRole("button", { name: /Delete Sunset Glow|Delete stack/ }));

    // The daemon's own sentence, naming the scene, beside the forced key.
    expect(await screen.findByText(/plays in Evening/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Delete anyway" }));
    await waitFor(() => expect(api.deleteStack).toHaveBeenCalledWith(STACK_ID, true));
  });
});

// The panel after the playing effect is deleted: the scene still names the deleted id, so the
// running effect cannot be the default any more — selecting it leaves the load effect with
// nothing to rerun and the panel on loading blocks for good.
describe("after the playing effect is deleted", () => {
  it("deleting the playing stack ends the panel on an effect that exists, and Undo loads the stack again", async () => {
    snapPlaying(STACK_ID, [AURORA_ROW, STACK_ROW]);
    api.deleteStack.mockImplementation(async () => {
      api.stack.mockRejectedValue(new ApiFailure(404, "not_found", "it is gone"));
      snapPlaying(STACK_ID, [AURORA_ROW]);
      return {
        ok: true,
        id: STACK_ID,
        presets_removed: 1,
        favorite_removed: true,
        note: "Sunset Glow was deleted, so the groups that played it are dark",
      };
    });
    await openStack();

    fireEvent.click(await screen.findByRole("button", { name: "Delete stack" }));
    await screen.findByText(/Delete Sunset Glow\?/);
    fireEvent.click(screen.getByRole("button", { name: /Delete Sunset Glow|Delete stack/ }));

    expect(await screen.findByRole("heading", { name: "Aurora" })).toBeTruthy();

    api.putStack.mockImplementation(async () => {
      snapPlaying(STACK_ID, [AURORA_ROW, STACK_ROW]);
      return heldDoc;
    });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("heading", { name: STACK_NAME })).toBeTruthy();
  });

  it("opening the page with a scene that names a deleted stack lands on an effect that exists", async () => {
    snapPlaying(STACK_ID, [AURORA_ROW]);
    page();
    expect(await screen.findByRole("heading", { name: "Aurora" })).toBeTruthy();
    expect(api.effect).not.toHaveBeenCalledWith(STACK_ID);
  });

  it("deleting the playing pattern ends the panel on an effect that exists", async () => {
    snapPlaying("pattern:Intake", [AURORA_ROW, PATTERN_ROW], [PATTERN_DOC]);
    api.deletePattern.mockImplementation(async () => {
      snapPlaying("pattern:Intake", [AURORA_ROW]);
      return { ok: true, id: "pattern:Intake", favorite_removed: false };
    });
    page();
    expect(await screen.findByRole("heading", { name: "Intake" })).toBeTruthy();

    fireEvent.click(await screen.findByRole("button", { name: "Delete pattern" }));
    expect(await screen.findByRole("heading", { name: "Aurora" })).toBeTruthy();
  });

  it("a_deleted_pattern_can_be_put_back_with_one_undo", async () => {
    snapPlaying("pattern:Intake", [AURORA_ROW, PATTERN_ROW], [PATTERN_DOC]);
    api.deletePattern.mockImplementation(async () => {
      api.pattern.mockRejectedValue(new ApiFailure(404, "not_found", "it is gone"));
      snapPlaying("pattern:Intake", [AURORA_ROW]);
      return { ok: true, id: "pattern:Intake", favorite_removed: true };
    });
    page();
    await screen.findByRole("heading", { name: "Intake" });

    // The pattern's detail has its star set (detailFor), so the delete removes it too.
    fireEvent.click(await screen.findByRole("button", { name: "Delete pattern" }));
    expect(await screen.findByText("Deleted Intake")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(api.putPattern).toHaveBeenCalledTimes(1));
    expect(api.putPattern.mock.calls[0]?.[0]).toBe("pattern:Intake");
    expect(api.putPattern.mock.calls[0]?.[1]).toEqual(PATTERN_DOC);
    await waitFor(() =>
      expect(api.setFavorite).toHaveBeenCalledWith("pattern:Intake", { favorite: true }),
    );
  });

  it("an Undo leaves a pattern saved under the same name since then", async () => {
    snapPlaying("pattern:Intake", [AURORA_ROW, PATTERN_ROW], [PATTERN_DOC]);
    page();
    await screen.findByRole("heading", { name: "Intake" });
    fireEvent.click(await screen.findByRole("button", { name: "Delete pattern" }));
    await screen.findByText("Deleted Intake");

    // The mock still answers the read: another window saved a new one meanwhile.
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText(/There is a new Intake now/)).toBeTruthy();
    expect(api.putPattern).not.toHaveBeenCalled();
  });

  it("deleting the playing HTML effect ends the panel on an effect that exists", async () => {
    snapPlaying("html:Storm", [AURORA_ROW, HTML_ROW]);
    api.deleteEffect.mockImplementation(async () => {
      snapPlaying("html:Storm", [AURORA_ROW]);
      return { ok: true, id: "html:Storm" };
    });
    page();
    expect(await screen.findByRole("heading", { name: "Storm" })).toBeTruthy();

    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    await screen.findByText(/Delete Storm\?/);
    fireEvent.click(await screen.findByRole("button", { name: "Delete with presets" }));

    expect(await screen.findByRole("heading", { name: "Aurora" })).toBeTruthy();
  });
});
