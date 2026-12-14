import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
import type { EffectSummary } from "@/proto/EffectSummary";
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
    create: spy("create"),
    remove: spy("remove"),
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

function mount(over: Partial<Parameters<typeof NewGroup>[0]> = {}) {
  const use = fake();
  const onCreateGroup = vi.fn();
  const onClose = vi.fn();
  render(
    <NewGroup
      lights={clone(DEMO_LIGHTS)}
      use={use}
      defaultName="Group 5"
      activeEffectId="aurora"
      onClose={onClose}
      onCreateGroup={onCreateGroup}
      {...over}
    />,
  );
  return { use, onCreateGroup, onClose };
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
});
