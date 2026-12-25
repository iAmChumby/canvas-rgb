import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { Status } from "@/proto/Status";

// Issue #933 (panel items) and #920: A-102 the bar mirror must say loading, not failed, while the
// effects list is still on its way. A-110 a saved pattern's explanation is not clamped and its
// Edit pattern key appears once. A-278 a very long name gets its own row in the head, not the
// narrow column beside the picture. A-280 a saved stack's layers are listed once, in the panel.

const { api } = vi.hoisted(() => ({
  api: {
    effect: vi.fn(),
    patchEffectDefaults: vi.fn(),
    setFavorite: vi.fn(),
    stacks: vi.fn(),
    stack: vi.fn(),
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
  cleanup();
  vi.restoreAllMocks();
  window.history.replaceState({}, "", "/effects/");
});

const LONG_NAME =
  "The Lantern Parade That Drifts Across The Dark Harbor Water At Dawn Light Light Light Li";

function detailFor(id: string): EffectDetail {
  const base = {
    favorite: false,
    user_presets: [],
    props: {},
  };
  if (id.startsWith("pattern:")) {
    return {
      ...base,
      schema: {
        id,
        name: "Ember Trail",
        description: "Pattern, strip of 12",
        needs: { screen: false, audio: false },
        properties: [],
        presets: [],
      },
    } as EffectDetail;
  }
  if (id.startsWith("stack:")) {
    return {
      ...base,
      schema: {
        id,
        name: "Sunset Glow",
        description: "2 layers: Gradient, Aurora",
        needs: { screen: false, audio: false },
        properties: [
          { key: "l1.speed", label: "Glow · Speed", kind: { type: "number", min: 0, max: 100, step: 1, default: 30 } },
          { key: "l2.tint", label: "Wash · Tint", kind: { type: "number", min: 0, max: 100, step: 1, default: 10 } },
        ],
        presets: [],
      },
    } as EffectDetail;
  }
  return {
    ...base,
    schema: {
      id,
      name: id === "html:long" ? LONG_NAME : "Aurora",
      description: "",
      needs: { screen: false, audio: false },
      properties: [
        { key: "speed", label: "Speed", kind: { type: "number", min: 0, max: 100, step: 1, default: 30 } },
      ],
      presets: [],
    },
    props: { speed: { type: "number", value: 30 } },
  } as EffectDetail;
}

const status = (active: string): Status =>
  ({
    active_effects: [active],
    active_scene: { id: "s", name: "Scene" },
  }) as unknown as Status;

function snap(active = "aurora", effectsError: string | null = null) {
  patchSnap({
    effects: [
      { id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
      { id: "html:long", name: LONG_NAME, description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
      { id: "pattern:Ember Trail", name: "Ember Trail", description: "Pattern, strip of 12", needs: { screen: false, audio: false }, favorite: false, kind: "pattern", built_on: { led_count: 12, arrangement: "strip" } },
      { id: "stack:Sunset Glow", name: "Sunset Glow", description: "2 layers: Gradient, Aurora", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
    ],
    effectsError,
    effectsFailed: [],
    patterns: [
      {
        id: "pattern:Ember Trail",
        built_on: { led_count: 12, arrangement: "strip" },
        frames: [{ colors: Array(12).fill("#ff5a40"), hold: 0 }],
        motion: { type: "none" },
      },
    ],
    patternsError: null,
    status: status(active),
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
  api.stacks.mockResolvedValue({ stacks: [] });
  api.stack.mockResolvedValue({ id: "stack:Sunset Glow", rev: 1, layers: [] });
  snap();
});

function page() {
  return render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <StripSlot kind="actions" />
      <EffectsView />
    </StripSlotsProvider>,
  );
}

describe("A-102: the bar mirror while the effects list is on its way", () => {
  it("says loading, not failed, until the request actually fails", async () => {
    patchSnap({ effects: null, effectsError: null });
    page();
    await waitFor(() =>
      expect(document.querySelector(".bar-context-mirror")?.textContent).toBe("Loading the effects"),
    );
    expect(screen.queryByText("Effects could not be read")).toBeNull();
  });

  it("says could not be read once the request has failed", async () => {
    patchSnap({ effects: null, effectsError: "the daemon did not answer" });
    page();
    await waitFor(() =>
      expect(document.querySelector(".bar-context-mirror")?.textContent).toBe("Effects could not be read"),
    );
  });
});

describe("A-110: a saved pattern's panel", () => {
  it("shows the whole explanation and one Edit pattern key", async () => {
    window.history.replaceState({}, "", "/effects/?effect=pattern%3AEmber%20Trail");
    page();
    await screen.findByRole("heading", { name: "Ember Trail" });
    const explanation = screen.getByText(/no settings of the pattern/);
    // The sentence is readable whole: no two-line clamp class on it.
    expect(explanation.className).not.toContain("rd-eff-desc");
    expect(screen.getAllByRole("button", { name: "Edit pattern" })).toHaveLength(1);
  });
});

describe("A-280: a saved stack's layers are listed once", () => {
  it("does not print the layer description again above the layer chips", async () => {
    snap("stack:Sunset Glow");
    page();
    await screen.findByRole("heading", { name: "Sunset Glow" });
    await waitFor(() => expect(screen.getByText("Glow")).toBeTruthy());
    expect(screen.getByText("Wash")).toBeTruthy();
    // The daemon's layer sentence appears once (the head's description line), not again in the panel.
    expect(screen.getAllByText("2 layers: Gradient, Aurora")).toHaveLength(1);
  });
});

describe("A-278: a very long effect name", () => {
  it("gives the name its own row across the head, not the column beside the picture", async () => {
    snap("html:long");
    page();
    const heading = await screen.findByRole("heading", { name: LONG_NAME });
    const nameRow = heading.closest(".rd-eff-name-row");
    expect(nameRow).toBeTruthy();
    // Its own row: the name row is a direct child of the head row grid, not squeezed inside the
    // beside-the-picture text column.
    expect(nameRow?.parentElement?.classList.contains("rd-eff-head-row")).toBe(true);
  });
});
