import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// The one-page New group (#751, settled design T5): devices, name and effect on one page,
// nothing written before Create, the active effect preselected and named in the summary.

const { api } = vi.hoisted(() => ({
  api: {
    lights: { flash: vi.fn(), list: vi.fn(), patch: vi.fn(), remove: vi.fn() },
    effect: vi.fn(),
    stacks: vi.fn(),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

import { patchSnap } from "@/lib/store";
import { DEMO_LIGHTS } from "@/lib/fixtures";
import { NewGroup } from "@/views/scenes/NewGroup";
import { TooltipLayer } from "@/components/AppTooltip";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { LightView } from "@/proto/LightView";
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

const clone = <T,>(value: T): T => structuredClone(value);

function fake(): UseScene & { calls: Record<string, unknown[][]> } {
  const calls: Record<string, unknown[][]> = {};
  const spy =
    (name: string) =>
    (...args: unknown[]) => {
      (calls[name] ??= []).push(args);
    };
  const active: Scene = { id: "gaming", name: "Gaming", rev: 1, groups: [] };
  const base: UseScene = {
    scene: active,
    scenes: [clone(active)],
    unassigned: clone(DEMO_LIGHTS),
    states: [],
    edit: spy("edit"),
    setProps: spy("setProps"),
    setBrightness: spy("setBrightness"),
    setActive: spy("setActive"),
    create: spy("create") as unknown as UseScene["create"],
    remove: (...args: unknown[]) => {
      (calls.remove ??= []).push(args);
      return Promise.resolve(true);
    },
    renameScene: spy("renameScene"),
    dryRunMove: spy("dryRunMove") as unknown as UseScene["dryRunMove"],
    moveGroup: spy("moveGroup") as unknown as UseScene["moveGroup"],
    reorderScenes: spy("reorderScenes"),
    reorderGroups: spy("reorderGroups"),
    undo: spy("undo"),
    redo: spy("redo"),
    canUndo: false,
    canRedo: false,
    undoLabel: null,
    ownsHistory: true,
    undoStep: () => null,
    error: null,
  };
  return Object.assign({ ...base }, { calls });
}

beforeEach(() => {
  api.lights.flash.mockReset();
  api.lights.flash.mockResolvedValue({ ok: true });
  api.stacks.mockReset();
  api.stacks.mockResolvedValue({ stacks: [] });
  api.effect.mockReset();
  api.effect.mockResolvedValue({
    schema: { id: "fire", name: "Fire", description: "", needs: { screen: false, audio: false }, properties: [], presets: [] },
    favorite: false,
    user_presets: [],
    props: {},
  });
  patchSnap({
    effects: [
      { id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
      { id: "fire", name: "Fire", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
    ] as unknown as EffectSummary[],
    patterns: [],
  });
});

afterEach(() => {
  cleanup();
});

const row = (id: string): HTMLElement => {
  const el = document.querySelector<HTMLElement>(`[data-light="${id}"]`);
  if (!el) throw new Error(`no row for ${id}`);
  return el;
};

function mount(over: Partial<Parameters<typeof NewGroup>[0]> = {}, sceneOverride?: Scene) {
  const use = fake();
  if (sceneOverride) use.scene = sceneOverride;
  const onCreateGroup = vi.fn();
  const onClose = vi.fn();
  const props: Parameters<typeof NewGroup>[0] = {
    lights: clone(DEMO_LIGHTS),
    use,
    defaultName: "Group 5",
    activeEffectId: "aurora",
    onClose,
    onCreateGroup,
    ...over,
  };
  const view = render(<NewGroup {...props} />);
  return {
    use,
    onCreateGroup,
    onClose,
    /** The same page again with a different lights list (a light was removed). */
    rerenderLights: (lights: LightView[]) => view.rerender(<NewGroup {...props} lights={lights} />),
  };
}

describe("the one-page New group (#751)", () => {
  it("the active effect is preselected and the summary says what Create will do", () => {
    mount();
    const aurora = screen.getByRole("button", { name: /Aurora/ });
    expect(aurora.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText(/starts playing Aurora on Create/)).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "Group name" }).getAttribute("value") ?? (screen.getByRole("textbox", { name: "Group name" }) as HTMLInputElement).value).toBe("Group 5");
  });

  it("Create sends the typed name, every picked device and the chosen effect, and not before", async () => {
    const { use, onCreateGroup } = mount();
    const a = DEMO_LIGHTS[0]?.light.id ?? "";
    const b = DEMO_LIGHTS[1]?.light.id ?? "";
    fireEvent.click(row(a));
    fireEvent.click(row(b));
    fireEvent.change(screen.getByRole("textbox", { name: "Group name" }), { target: { value: "Desk fans" } });
    fireEvent.click(screen.getByRole("button", { name: /Fire/ }));
    // Nothing has been written: the page only hands the choice over on Create.
    expect(use.calls.edit).toBeUndefined();
    expect(onCreateGroup).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    await waitFor(() => expect(onCreateGroup).toHaveBeenCalledTimes(1));
    expect(onCreateGroup).toHaveBeenCalledWith({
      name: "Desk fans",
      members: [a, b],
      plays: { type: "effect", effect: "fire", props: {} },
    });
    expect(use.calls.edit).toBeUndefined();
  });

  it("Cancel closes with nothing created and nothing written", () => {
    const { use, onCreateGroup, onClose } = mount();
    fireEvent.click(row(DEMO_LIGHTS[0]?.light.id ?? ""));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onCreateGroup).not.toHaveBeenCalled();
    expect(use.calls.edit).toBeUndefined();
  });

  it("the refusal stands at the top of the Devices section, where the focus lands (#751 round 2)", () => {
    const { onCreateGroup } = mount();
    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    const devices = screen.getByRole("region", { name: "Devices" });
    const alert = within(devices).getByRole("alert");
    expect(alert.textContent).toBe("Choose at least one device");
    expect(screen.getByTestId("new-group-devices")).toBe(document.activeElement);
    expect(onCreateGroup).not.toHaveBeenCalled();
    // The summary line still says what Create will do.
    expect(screen.getByText(/starts playing Aurora on Create/)).toBeTruthy();
  });

  it("the alert is still in the document after the focus move it asks for (#751 round 3)", async () => {
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    // The focus move runs after the refusal renders, and the refusal survives it.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("new-group-devices")));
    expect(screen.getByRole("alert").textContent).toBe("Choose at least one device");
    expect(screen.getByTestId("new-group-devices").contains(screen.getByRole("alert"))).toBe(true);
  });

  it("the page opens without focusing the name field, so nothing scrolls to it (#751 round 2)", () => {
    mount();
    const field = screen.getByRole("textbox", { name: "Group name" }) as HTMLInputElement;
    expect(document.activeElement).not.toBe(field);
    expect(field.selectionStart).toBe(field.selectionEnd);
  });

  it("a name left blank falls back to the prefilled Group N", async () => {
    const { onCreateGroup } = mount();
    fireEvent.click(row(DEMO_LIGHTS[0]?.light.id ?? ""));
    fireEvent.change(screen.getByRole("textbox", { name: "Group name" }), { target: { value: "  " } });
    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    await waitFor(() => expect(onCreateGroup).toHaveBeenCalledTimes(1));
    expect(onCreateGroup).toHaveBeenCalledWith(expect.objectContaining({ name: "Group 5" }));
    expect(within(document.body).getByText(/starts playing Aurora/)).toBeTruthy();
  });

  /** A scene whose two groups both play the same HTML effect: two runtimes by the daemon's count. */
  const atHtmlLimit = (): Scene => ({
    id: "gaming",
    name: "Gaming",
    rev: 1,
    groups: ["g-one", "g-two"].map((id) => ({
      id,
      name: id,
      members: [DEMO_LIGHTS[0]?.light.id ?? ""],
      plays: { type: "effect", effect: "html:a", props: {} },
      mode: "flow_across" as const,
      brightness: 100,
    })),
  });

  const withEffects = (extra: { id: string; name: string }[]) =>
    patchSnap({
      effects: [
        { id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
        { id: "fire", name: "Fire", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
        ...extra.map((e) => ({ ...e, description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" })),
      ] as unknown as EffectSummary[],
    });

  it("a blocked playing effect is not preselected, and the summary says why (#751 round 4)", async () => {
    withEffects([
      { id: "html:a", name: "A" },
      { id: "html:glow", name: "Glow" },
    ]);
    // The daemon counts runtimes per group (canvas-daemon scenes.rs html_runtime_count): two
    // groups playing html:a are two runtimes, so a third HTML effect is over the limit of 2.
    const { onCreateGroup } = mount({ activeEffectId: "html:glow" }, atHtmlLimit());
    expect(screen.getByRole("button", { name: /Glow/ }).getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByRole("button", { name: /Off/ }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText(/plays nothing/)).toBeTruthy();
    // The summary says why the playing effect was skipped.
    expect(screen.getByText(/Glow is skipped, the scene already runs 2 HTML effects/)).toBeTruthy();
    fireEvent.click(row(DEMO_LIGHTS[0]?.light.id ?? ""));
    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    await waitFor(() => expect(onCreateGroup).toHaveBeenCalledTimes(1));
    expect(onCreateGroup).toHaveBeenCalledWith(expect.objectContaining({ plays: { type: "off" } }));
  });

  it("a stack named by name, in another case, still blocks an HTML effect (#804)", async () => {
    withEffects([{ id: "html:glow", name: "Glow" }]);
    api.stacks.mockResolvedValue({
      stacks: [{ id: "stack:Twice", name: "Twice", layers: 2, html_layers: 2, missing: [] }],
    });
    // The scene holds "  twice ": the daemon matches it to stack:Twice/Twice, so its two
    // runtimes are taken and a third HTML effect cannot be played.
    const scene: Scene = {
      id: "gaming",
      name: "Gaming",
      rev: 1,
      groups: [
        {
          id: "g-one",
          name: "One",
          members: [DEMO_LIGHTS[0]?.light.id ?? ""],
          plays: { type: "effect", effect: "  twice ", props: {} },
          mode: "flow_across",
          brightness: 100,
        },
      ],
    };
    mount({ activeEffectId: "html:glow" }, scene);
    const glow = await screen.findByRole("button", { name: /Glow/ });
    await waitFor(() => expect(glow.getAttribute("aria-disabled")).toBe("true"));
  });

  it("a stack whose HTML layers are unread is blocked, and a failed read is shown (#804)", async () => {
    withEffects([{ id: "stack:big", name: "Big stack" }]);
    let refuseStacks: (why: unknown) => void = () => {};
    api.stacks.mockImplementation(
      () =>
        new Promise((_resolve, refuse) => {
          refuseStacks = refuse;
        }),
    );
    const scene: Scene = {
      id: "gaming",
      name: "Gaming",
      rev: 1,
      groups: [
        {
          id: "g-one",
          name: "One",
          members: [DEMO_LIGHTS[0]?.light.id ?? ""],
          plays: { type: "effect", effect: "html:a", props: {} },
          mode: "flow_across",
          brightness: 100,
        },
      ],
    };
    mount({ activeEffectId: null }, scene);
    const stackRow = await screen.findByRole("button", { name: /Big stack/ });
    // Unknown is not zero: no choice while its layers are unread.
    expect(stackRow.getAttribute("aria-disabled")).toBe("true");
    expect(within(stackRow).getByText("Checking HTML use")).toBeTruthy();
    fireEvent.click(stackRow);
    expect(stackRow.getAttribute("aria-pressed")).toBe("false");
    // The read fails: the page says so through the error anatomy, and the row stays blocked.
    await act(async () => refuseStacks(new Error("The lights service did not answer.")));
    expect(await screen.findByText(/The HTML use could not be checked/)).toBeTruthy();
    expect(stackRow.getAttribute("aria-disabled")).toBe("true");
  });

  it("does not preselect or create a stack while its slots are unknown (#804 round 5)", async () => {
    withEffects([{ id: "stack:big", name: "Big stack" }]);
    let refuseStacks: (why: unknown) => void = () => {};
    api.stacks.mockImplementation(
      () =>
        new Promise((_resolve, refuse) => {
          refuseStacks = refuse;
        }),
    );
    const { onCreateGroup } = mount({ activeEffectId: "stack:big" });
    const stackRow = await screen.findByRole("button", { name: /Big stack/ });
    // The playing stack is not preselected while its slots are unknown...
    expect(stackRow.getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByText(/Big stack is skipped, its HTML use is still being checked/)).toBeTruthy();
    // ...and when the read fails it is skipped as unknown.
    await act(async () => refuseStacks(new Error("The lights service did not answer.")));
    expect(screen.getByText(/Big stack is skipped, its HTML use is unknown/)).toBeTruthy();
    fireEvent.click(row(DEMO_LIGHTS[0]?.light.id ?? ""));
    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    await waitFor(() => expect(onCreateGroup).toHaveBeenCalledTimes(1));
    // Nothing about the stack is written: the page fell back to Off.
    expect(onCreateGroup).toHaveBeenCalledWith(expect.objectContaining({ plays: { type: "off" } }));
  });

  it("an HTML choice waits while a stack the scene uses is unread, and Try again asks again (#804 round 5)", async () => {
    withEffects([{ id: "html:glow", name: "Glow" }]);
    let refuseStacks: (why: unknown) => void = () => {};
    api.stacks.mockImplementation(
      () =>
        new Promise((_resolve, refuse) => {
          refuseStacks = refuse;
        }),
    );
    const scene: Scene = {
      id: "gaming",
      name: "Gaming",
      rev: 1,
      groups: [
        {
          id: "g-one",
          name: "One",
          members: [DEMO_LIGHTS[0]?.light.id ?? ""],
          plays: { type: "effect", effect: "stack:Twice", props: {} },
          mode: "flow_across",
          brightness: 100,
        },
      ],
    };
    mount({ activeEffectId: "html:glow" }, scene);
    const glow = await screen.findByRole("button", { name: /Glow/ });
    // The scene holds a stack whose slots are unread: the total is unknown, so the HTML row waits.
    expect(glow.getAttribute("aria-disabled")).toBe("true");
    // The playing effect is skipped while the total is unknown, and the summary says why.
    expect(screen.getByText(/Glow is skipped, its HTML use is still being checked/)).toBeTruthy();
    await act(async () => refuseStacks(new Error("The lights service did not answer.")));
    expect(await screen.findByText(/The HTML use could not be checked/)).toBeTruthy();
    // Try again asks the route again.
    const asked = api.stacks.mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(api.stacks.mock.calls.length).toBe(asked + 1));
  });

  it("a blocked row gives its reason from anywhere on it, with the name too when that is cut (#882)", () => {
    withEffects([{ id: "html:a", name: "A" }, { id: "html:glow", name: "Glow" }]);
    mount({ activeEffectId: "html:glow" }, atHtmlLimit());
    render(<TooltipLayer />);
    const name = screen.getByText("Glow", { selector: "[data-tip-cut]" });
    const bubble = () => document.querySelector<HTMLElement>(".tip-layer")!;
    const why = "A scene runs 2 HTML effects at a time.";
    fireEvent.pointerOver(name);
    expect(bubble().dataset.shown).toBe("true");
    expect(bubble().textContent).toBe(why);
    fireEvent.pointerOver(document.body);
    name.style.overflow = "hidden";
    Object.defineProperty(name, "scrollWidth", { configurable: true, value: 200 });
    Object.defineProperty(name, "clientWidth", { configurable: true, value: 100 });
    fireEvent.pointerOver(name);
    expect(bubble().textContent).toBe(`Glow\n${why}`);
  });

  it("a second Enter while a create is running creates nothing more (#751 round 4)", async () => {
    withEffects([{ id: "ember", name: "Ember" }]);
    let resolveEffect: (v: unknown) => void = () => {};
    api.effect.mockImplementation((id: string) =>
      id === "ember"
        ? new Promise((r) => {
            resolveEffect = r;
          })
        : Promise.resolve({ schema: { id: "fire", name: "Fire", description: "", needs: {}, properties: [], presets: [] }, favorite: false, user_presets: [], props: {} }),
    );
    const { onCreateGroup } = mount({ activeEffectId: "ember" });
    fireEvent.click(row(DEMO_LIGHTS[0]?.light.id ?? ""));
    const field = screen.getByRole("textbox", { name: "Group name" });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Enter" });
    resolveEffect({
      schema: { id: "ember", name: "Ember", description: "", needs: {}, properties: [], presets: [] },
      favorite: false,
      user_presets: [],
      props: {},
    });
    await waitFor(() => expect(onCreateGroup).toHaveBeenCalledTimes(1));
  });

  it("Escape during the effect read creates nothing (#751 round 4)", async () => {
    withEffects([{ id: "flame", name: "Flame" }]);
    let resolveEffect: (v: unknown) => void = () => {};
    api.effect.mockImplementation((id: string) =>
      id === "flame"
        ? new Promise((r) => {
            resolveEffect = r;
          })
        : Promise.resolve({ schema: { id: "fire", name: "Fire", description: "", needs: {}, properties: [], presets: [] }, favorite: false, user_presets: [], props: {} }),
    );
    const { onCreateGroup, onClose } = mount({ activeEffectId: "flame" });
    fireEvent.click(row(DEMO_LIGHTS[1]?.light.id ?? ""));
    const field = screen.getByRole("textbox", { name: "Group name" });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
    resolveEffect({
      schema: { id: "flame", name: "Flame", description: "", needs: {}, properties: [], presets: [] },
      favorite: false,
      user_presets: [],
      props: {},
    });
    await act(async () => {});
    expect(onCreateGroup).not.toHaveBeenCalled();
  });

  it("a picked light that leaves the lights list is unpicked, and Create refuses again (#751 round 4)", () => {
    const { rerenderLights, onCreateGroup } = mount();
    fireEvent.click(row(DEMO_LIGHTS[0]?.light.id ?? ""));
    expect(screen.getByText("1 selected")).toBeTruthy();
    rerenderLights(clone(DEMO_LIGHTS).slice(1));
    expect(screen.getByText("0 selected")).toBeTruthy();
    expect(screen.getByText(/no devices yet/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create group" }));
    expect(screen.getByRole("alert").textContent).toBe("Choose at least one device");
    expect(onCreateGroup).not.toHaveBeenCalled();
  });
});
