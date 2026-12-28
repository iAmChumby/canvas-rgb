import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Status } from "@/proto/Status";
import type { StackLayer } from "@/proto/StackLayer";
import { ApiFailure } from "@/lib/errors";
import { LOAD_DELAY_MS } from "@/lib/loadDelay";
import { patchSnap } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Issue #296: four places in the editor waited for the daemon with no sign: the stack builder's
// preview canvas, the Import and Replace buttons, and the path that starts a stopped effect when an
// edit lands on it (which goes through the Activate button). Each now shows the editor's standard
// wait — `aria-busy` on the control or the canvas, the spinner after `LOAD_DELAY_MS` — and drops it
// when the answer lands.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { api, frames } = vi.hoisted(() => {
  const api = {
    effect: vi.fn(),
    patchActiveProps: vi.fn(),
    patchEffectDefaults: vi.fn(),
    activateEffect: vi.fn(),
    setFavorite: vi.fn(),
    deleteEffect: vi.fn(),
    effectSource: vi.fn(),
    importEffect: vi.fn(),
    inspectEffect: vi.fn(),
    createPreset: vi.fn(),
    replacePreset: vi.fn(),
    deletePreset: vi.fn(),
    effectThumbnail: vi.fn(),
  };
  // The stack preview feed: the tests emit frames by hand.
  const frames = new Set<(frame: { width: number; height: number; rgb: Uint8Array }) => void>();
  return { api, frames };
});

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/store")>()),
  refreshAll: () => Promise.resolve(),
}));
vi.mock("@/lib/stackPreview", () => ({
  startStackPreview: vi.fn(),
  stopStackPreview: vi.fn(),
  setStackPreviewStack: vi.fn(),
  onStackFrame: (listener: (frame: { width: number; height: number; rgb: Uint8Array }) => void) => {
    frames.add(listener);
    return () => frames.delete(listener);
  },
  onStackPreviewFeed: () => () => undefined,
}));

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
  // jsdom's File carries no text(); the import reads the file with it.
  if (typeof File.prototype.text !== "function") {
    Object.defineProperty(File.prototype, "text", {
      value: async function text() {
        return "<html></html>";
      },
      configurable: true,
    });
  }
});

beforeEach(() => {
  vi.useFakeTimers();
  for (const fn of Object.values(api)) fn.mockReset();
  api.effect.mockImplementation((id: string) =>
    Promise.resolve({
      schema: {
        id,
        name: "Aurora",
        description: "",
        needs: { screen: false, audio: false },
        properties: [{ key: "speed", label: "Speed", kind: { type: "number", min: 0, max: 100, step: 1, default: 30 } }],
        presets: [],
      },
      favorite: false,
      user_presets: [],
      props: { speed: { type: "number", value: 30 } },
    }),
  );
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  patchSnap({
    effects: [{ id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" }],
    effectsError: null,
    effectsFailed: [],
    status: {
      active_effects: ["aurora"],
      active_scene: { id: "s", name: "Scene" },
    } as unknown as Status,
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
});

afterEach(() => {
  cleanup();
  frames.clear();
  vi.useRealTimers();
});

const spinnerIn = (el: Element) => el.querySelector(".spin");
const advance = async (ms: number) => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
};

describe("the stack builder's preview canvas", () => {
  const layer = {
    id: "l1",
    name: "Heat",
    effect: "fire",
    props: {},
    blend: "add",
    opacity: 70,
    visible: true,
    area: { kind: "rect", x: 16, y: 150, width: 110, height: 46 },
  } as unknown as StackLayer;

  const renderStage = async () => {
    const { Stage } = await import("@/views/effects/Stage");
    return render(
      <Stage
        stack={{ id: "stack:T", layers: [layer] }}
        canvas={null}
        devices={null}
        picked={null}
        parts={false}
        onSelect={() => undefined}
      />,
    );
  };

  it("is aria-busy and waits as a held box, then a skeleton, then nothing once a frame lands", async () => {
    const { container } = await renderStage();
    const canvas = container.querySelector(".rd-canvas canvas") as HTMLCanvasElement;
    expect(canvas.getAttribute("role")).toBe("img");
    expect(canvas.getAttribute("aria-busy")).toBe("true");
    expect(canvas.dataset.wait).toBe("held");

    await advance(LOAD_DELAY_MS);
    expect(canvas.dataset.wait).toBe("shown");

    const frame = { width: 320, height: 200, rgb: new Uint8Array(320 * 200 * 3) };
    act(() => {
      for (const listener of [...frames]) listener(frame);
    });
    expect(canvas.dataset.wait).toBeUndefined();
    expect(canvas.getAttribute("aria-busy")).toBeNull();
  });
});

describe("the Import button", () => {
  const pick = (input: HTMLInputElement, file: File) => {
    fireEvent.change(input, { target: { files: [file] } });
  };
  const file = () => {
    const f = new File(["<html></html>"], "comet.html", { type: "text/html" });
    // jsdom's File carries no text(); the import reads the file with it.
    Object.defineProperty(f, "text", { value: async () => "<html></html>" });
    return f;
  };
  const importButton = () => screen.getByRole("button", { name: "Import" });

  const CLEAN = { ok: true, diagnostics: [], omitted: 0 };

  it("shows the busy wait while the import is out, and drops it when it lands", async () => {
    let checked: (answer: unknown) => void = () => undefined;
    api.inspectEffect.mockImplementationOnce(() => new Promise((resolve) => (checked = resolve)));
    let land: (answer: unknown) => void = () => undefined;
    api.importEffect.mockImplementation(
      () =>
        new Promise((resolve) => {
          land = resolve;
        }),
    );
    render(
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>,
    );
    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    pick(input, file());
    // From the pick on: first the check, then the import, with no gap between them.
    expect(importButton().getAttribute("aria-busy")).toBe("true");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(api.inspectEffect).toHaveBeenCalledTimes(1);
    expect(importButton().getAttribute("aria-busy")).toBe("true");
    await act(async () => {
      checked(CLEAN);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(api.importEffect).toHaveBeenCalledTimes(1);
    // The import is out: the button is aria-busy, and no spinner before the delay.
    expect(importButton().getAttribute("aria-busy")).toBe("true");
    expect(spinnerIn(importButton())).toBeNull();

    await advance(LOAD_DELAY_MS);
    expect(spinnerIn(importButton())).not.toBeNull();

    await act(async () => {
      land({ effect: { id: "html:comet", name: "Comet", description: "d", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" }, replaced: false });
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(importButton().getAttribute("aria-busy")).toBeNull();
    expect(spinnerIn(importButton())).toBeNull();
  });

  it("the Replace button shows the busy wait while the replace is out, and drops it when it lands", async () => {
    api.inspectEffect.mockResolvedValueOnce(CLEAN);
    api.importEffect.mockRejectedValueOnce(new ApiFailure(409, "conflict", "comet.html exists already"));
    let land: (answer: unknown) => void = () => undefined;
    api.importEffect.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          land = resolve;
        }),
    );
    render(
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>,
    );
    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    pick(input, file());
    // The clash is answered: the note asks for a replace.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    const replace = screen.getByRole("button", { name: "Replace" });
    expect(replace.getAttribute("aria-busy")).toBeNull();

    fireEvent.click(replace);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(replace.getAttribute("aria-busy")).toBe("true");
    expect(spinnerIn(replace)).toBeNull();

    await advance(LOAD_DELAY_MS);
    expect(spinnerIn(replace)).not.toBeNull();

    await act(async () => {
      land({ effect: { id: "html:comet", name: "Comet", description: "d", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" }, replaced: true });
      await vi.advanceTimersByTimeAsync(0);
    });
    // The ask is gone with the replace (the note unmounts), and the Import key is not busy any more.
    expect(screen.queryByRole("button", { name: "Replace" })).toBeNull();
    expect(importButton().getAttribute("aria-busy")).toBeNull();
    expect(spinnerIn(importButton())).toBeNull();
  });
});

describe("an edit to an effect", () => {
  it("writes the starting values through the defaults route and never starts it", async () => {
    // The effect is stopped: an edit changes what the next group starts from, nothing more.
    patchSnap({
      status: {
        active_effects: [],
        active_scene: { id: "s", name: "Scene" },
      } as unknown as Status,
    });
    api.patchEffectDefaults.mockImplementation(() => new Promise<void>(() => undefined));
    vi.useRealTimers();
    render(
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>,
    );
    const speed = await screen.findByLabelText("Speed value");
    vi.useFakeTimers();
    fireEvent.focus(speed);
    fireEvent.change(speed, { target: { value: "55" } });
    fireEvent.blur(speed);

    await advance(60); // the write debounce
    expect(api.patchEffectDefaults).toHaveBeenCalledTimes(1);
    expect(api.patchEffectDefaults).toHaveBeenCalledWith("aurora", { speed: { type: "number", value: 55 } });
    expect(api.activateEffect).not.toHaveBeenCalled();
    expect(api.patchActiveProps).not.toHaveBeenCalled();
    // The Activate path is the reader's own: it never waits for this write.
    const play = screen.getByRole("button", { name: "Play" });
    expect(play.getAttribute("aria-busy")).toBeNull();
  });
});
