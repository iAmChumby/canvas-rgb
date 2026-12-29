import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { Status } from "@/proto/Status";

// Issue #918, effects page: an answer or leftover state must never land on the effect that is
// on screen now. A-113: another window switching the playing effect must not reload (and reset)
// the effect this window picked while a slider edit is waiting. A-114: a failed save rolls back
// only the keys nobody edited again. A-122: while the next effect loads, the panel still shows
// the previous one, so every control is held (aria-disabled after a short delay, focus kept)
// and no control can act on the effect whose name is not shown.

const { api } = vi.hoisted(() => ({
  api: {
    effect: vi.fn(),
    patchEffectDefaults: vi.fn(),
    activateEffect: vi.fn(),
    setFavorite: vi.fn(),
    deleteEffect: vi.fn(),
    effectSource: vi.fn(),
    importEffect: vi.fn(),
    createPreset: vi.fn(),
    replacePreset: vi.fn(),
    deletePreset: vi.fn(),
    effectThumbnail: vi.fn(),
    stacks: vi.fn(),
    stack: vi.fn(),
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
});

const NAMES: Record<string, string> = {
  "html:aurora": "Aurora",
  "html:other": "Other",
  aurora: "Aurora",
  other: "Other",
};

function detail(id: string): EffectDetail {
  return {
    schema: {
      id,
      name: NAMES[id] ?? id,
      description: "",
      needs: { screen: false, audio: false },
      properties: [
        { key: "speed", label: "Speed", kind: { type: "number", min: 0, max: 100, step: 1, default: 30 } },
        { key: "glow", label: "Glow", kind: { type: "number", min: 0, max: 100, step: 1, default: 10 } },
      ],
      presets: [{ name: "Fast", props: { speed: { type: "number", value: 80 } } }],
    },
    favorite: false,
    user_presets: [],
    props: { speed: { type: "number", value: 30 }, glow: { type: "number", value: 10 } },
  };
}

const status = (active: string): Status =>
  ({
    active_effects: [active],
    active_scene: { id: "s", name: "Scene" },
  }) as unknown as Status;

function snap(active = "html:aurora") {
  patchSnap({
    effects: [
      { id: "html:aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
      { id: "html:other", name: "Other", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
    ],
    effectsError: null,
    effectsFailed: [],
    status: status(active),
    scenes: {
      active: "s",
      scenes: [
        {
          id: "s",
          name: "Scene",
          rev: 1,
          groups: [
            { id: "g", name: "Everything", members: [], plays: { type: "effect", effect: "html:aurora", props: {} }, mode: "flow_across", brightness: 100 },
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
  api.effect.mockImplementation((id: string) => Promise.resolve(detail(id)));
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  api.patchEffectDefaults.mockResolvedValue(undefined);
  api.stacks.mockResolvedValue({ stacks: [] });
  snap();
});

function page() {
  return render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <EffectsView />
    </StripSlotsProvider>,
  );
}

const slider = (label: string) =>
  waitFor(() => {
    const found = Array.from(document.querySelectorAll<HTMLElement>('[role="slider"]')).find(
      (el) => el.getAttribute("aria-label") === label,
    );
    if (!found) throw new Error(`no ${label} slider yet`);
    return found;
  });

describe("A-113: another window switches the playing effect during an edit", () => {
  it("does not reload the picked effect or snap its slider back", async () => {
    page();
    const speed = await slider("Speed");
    expect(speed.getAttribute("aria-valuenow")).toBe("30");
    // Explicitly pick Aurora in this window, so the selection is this window's own.
    fireEvent.click(screen.getByRole("button", { name: /^Aurora/ }));
    // This window picked Aurora itself and edits it; the debounced save is still waiting.
    fireEvent.keyDown(speed, { key: "ArrowRight" });
    expect(speed.getAttribute("aria-valuenow")).toBe("31");

    // Another window starts a different effect: activeId changes under this window.
    await act(async () => {
      snap("html:other");
    });

    // The waiting edit still goes to Aurora, and the slider keeps it on screen.
    await waitFor(() => expect(api.patchEffectDefaults).toHaveBeenCalledWith("html:aurora", expect.objectContaining({ speed: { type: "number", value: 31 } })));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 120));
    });
    expect(speed.getAttribute("aria-valuenow")).toBe("31");
    await screen.findByText("Saved");
  });

  it("a slow detail answer does not wipe an edit made while it was out", async () => {
    page();
    const speed = await slider("Speed");
    // A preset lands and asks for a reload; hold that reload's answer back.
    let release: ((d: EffectDetail) => void) | null = null;
    let calls = 0;
    // Every answer from here on is held: the preset's reload is the next call, and it lags.
    api.effect.mockImplementation(() => {
      calls += 1;
      return new Promise<EffectDetail>((resolve) => {
        release = resolve;
      });
    });
    api.activateEffect.mockResolvedValue(undefined);
    fireEvent.click(await screen.findByRole("button", { name: /^Apply preset Fast/ }));
    await waitFor(() => expect(calls).toBeGreaterThanOrEqual(1));

    // The person edits the slider before the slow answer lands.
    fireEvent.keyDown(speed, { key: "ArrowRight" });
    expect(speed.getAttribute("aria-valuenow")).toBe("31");

    await act(async () => {
      release?.(detail("html:aurora"));
    });
    // The edit made during the load is still the value on screen (and the next to save).
    expect(speed.getAttribute("aria-valuenow")).toBe("31");
  });
});

describe("A-114: a failed save with a newer edit waiting", () => {
  it("rolls back only the key nobody edited again", async () => {
    page();
    const speed = await slider("Speed");
    const glow = await slider("Glow");
    let rejectFirst: ((e: Error) => void) | null = null;
    api.patchEffectDefaults
      .mockImplementationOnce(
        () =>
          new Promise((_resolve, reject) => {
            rejectFirst = reject;
          }),
      )
      .mockResolvedValue(undefined);

    fireEvent.keyDown(speed, { key: "ArrowRight" }); // 30 -> 31, first save goes out
    await waitFor(() => expect(api.patchEffectDefaults).toHaveBeenCalledTimes(1));
    fireEvent.keyDown(speed, { key: "ArrowRight" }); // 31 -> 32, waiting its debounce
    fireEvent.keyDown(glow, { key: "ArrowRight" }); // 10 -> 11, also waiting

    await act(async () => {
      rejectFirst?.(new Error("the daemon did not answer"));
    });

    // The newer edits stay on screen; the failed key is not reset to the saved 30.
    expect(speed.getAttribute("aria-valuenow")).toBe("32");
    expect(glow.getAttribute("aria-valuenow")).toBe("11");
    // And the waiting edits reach the daemon.
    await waitFor(() =>
      expect(api.patchEffectDefaults).toHaveBeenCalledWith(
        "html:aurora",
        expect.objectContaining({ speed: { type: "number", value: 32 }, glow: { type: "number", value: 11 } }),
      ),
    );
    expect(screen.queryByText("Not saved")).toBeNull();
  });

  it("still rolls back a key with no newer edit", async () => {
    page();
    const speed = await slider("Speed");
    api.patchEffectDefaults.mockRejectedValueOnce(new Error("the daemon did not answer"));
    fireEvent.keyDown(speed, { key: "ArrowRight" });
    await screen.findByText("Not saved");
    expect(speed.getAttribute("aria-valuenow")).toBe("30");
  });
});

describe("A-122: controls held while the next effect loads", () => {
  it("a click on Delete while the next effect loads cannot name or remove the wrong one, and focus stays", async () => {
    page();
    const speed = await slider("Speed");
    await screen.findByRole("heading", { name: "Aurora" });

    // Switching to Other: hold its detail answer back, so Aurora's panel stays on screen.
    let releaseOther: ((d: EffectDetail) => void) | null = null;
    const original = api.effect.getMockImplementation() as (id: string) => Promise<EffectDetail>;
    api.effect.mockImplementation((id: string) =>
      id === "html:other"
        ? new Promise<EffectDetail>((resolve) => {
            releaseOther = resolve;
          })
        : original(id),
    );
    speed.focus();
    fireEvent.click(screen.getByRole("button", { name: /^Other/ }));
    // The previous panel is still the one shown while the answer is out.
    expect(screen.getByRole("heading", { name: "Aurora" })).toBeTruthy();

    // Past the short delay the hold shows, without taking the keyboard focus away.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 300));
    });
    expect(document.activeElement).toBe(speed);
    expect(speed.getAttribute("aria-disabled")).toBe("true");
    expect(speed.getAttribute("tabindex")).toBe("0");

    // Moving the held slider sends nothing anywhere, least of all to Other.
    fireEvent.keyDown(speed, { key: "ArrowRight" });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 120));
    });
    expect(api.patchEffectDefaults).not.toHaveBeenCalledWith("html:other", expect.anything());
    expect(speed.getAttribute("aria-valuenow")).toBe("30");

    // Delete is held the same way: no question opens naming Aurora for Other's id.
    const remove = screen.getByRole("button", { name: "Delete effect" }) as HTMLButtonElement;
    expect(remove.disabled).toBe(false);
    expect(remove.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(remove);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(screen.queryByText(/Delete Aurora\?/)).toBeNull();
    expect(api.deleteEffect).not.toHaveBeenCalled();

    // Edit and Run are held too, through aria-disabled rather than disabled.
    const edit = screen.getByRole("button", { name: "Edit code" }) as HTMLButtonElement;
    expect(edit.disabled).toBe(false);
    expect(edit.getAttribute("aria-disabled")).toBe("true");
    const run = screen.getByRole("button", { name: /^Play/ }) as HTMLButtonElement;
    expect(run.disabled).toBe(false);
    expect(run.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(run);
    expect(api.activateEffect).not.toHaveBeenCalled();

    // When the slow answer lands, the panel is Other's and its controls work again.
    await act(async () => {
      releaseOther?.(detail("html:other"));
    });
    await screen.findByRole("heading", { name: "Other" });
    const otherSpeed = await slider("Speed");
    await waitFor(() => expect(otherSpeed.getAttribute("aria-disabled")).toBeNull());
  });

  it("a fast load shows no hold at all", async () => {
    page();
    await slider("Speed");
    await screen.findByRole("heading", { name: "Aurora" });
    fireEvent.click(screen.getByRole("button", { name: /^Other/ }));
    await screen.findByRole("heading", { name: "Other" });
    const otherSpeed = await slider("Speed");
    expect(otherSpeed.getAttribute("aria-disabled")).toBeNull();
    expect(otherSpeed.getAttribute("tabindex")).toBe("0");
  });
});
