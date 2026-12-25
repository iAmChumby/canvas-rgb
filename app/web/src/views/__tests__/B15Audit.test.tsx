import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { notify } from "@/components/Notify";
import { InspectorSection } from "@/components/InspectorSection";
import { patchSnap } from "@/lib/store";
import type { GroupCanvas } from "@/lib/groupCanvas";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { StackLayer } from "@/proto/StackLayer";
import { Inspector } from "@/views/effects/Inspector";
import { LayerList } from "@/views/effects/LayerList";
import { Library } from "@/views/effects/Library";
import { PresetStrip } from "@/views/effects/PresetStrip";
import { StackAreaPicker } from "@/views/effects/StackAreaPicker";
import { ChooseEffectPopover, NameStackDialog } from "@/views/effects/StackOverlays";
import { DraftMirror } from "@/views/effects/draftMirror";
import { useStackEdits } from "@/views/effects/useStackEdits";

// The B15 audit batch (#724, #732, #734, #737, #742, #744, #745, #746, #757): a collapsed section
// names its values, a layer renames and moves without a gesture, Delete on a row no longer
// deletes, deleting a layer offers Undo where it happened, the library search says its scope and
// carries its glyph, the area picker answers a drag or a device click in any mode and can be
// driven from the keyboard, the name dialog states its rule up front with a visible label, and
// the choose-effect list says loading, empty and failed apart.

vi.mock("@/components/Notify", () => ({ notify: vi.fn() }));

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
  // jsdom's elements carry no pointer capture; the desk asks for it and asks back.
  Element.prototype.setPointerCapture = () => {};
  Element.prototype.releasePointerCapture = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  patchSnap({ effects: null, effectsError: null });
  vi.clearAllMocks();
});

const effect = (id: string, name: string): EffectSummary => ({
  id,
  name,
  description: `${name} description`,
  needs: { inputs: [] } as unknown as EffectSummary["needs"],
  favorite: false,
  kind: "canvas" as EffectSummary["kind"],
});

const layer = (id: string, name: string, over: Partial<StackLayer> = {}): StackLayer => ({
  id,
  name,
  effect: "rain",
  props: {},
  area: { kind: "canvas" },
  blend: "screen",
  opacity: 80,
  visible: true,
  ...over,
});

const handlers = () => ({
  onPick: vi.fn(),
  onRemove: vi.fn(),
  onGripDown: vi.fn(),
  onGripKey: vi.fn(),
  onReorder: vi.fn(),
  onToggleVisible: vi.fn(),
  onBeginRename: vi.fn(),
  onRenameText: vi.fn(),
  onRenameCommit: vi.fn(),
  onRenameEscape: vi.fn(),
  onRemoveMask: vi.fn(),
  onOpenMaskPicker: vi.fn(),
});

function listElements(layers: StackLayer[], h = handlers(), picked: string | null = layers[0]?.id ?? null) {
  return (
    <LayerList
      layers={layers}
      picked={picked}
      statuses={{}}
      schemas={{}}
      effects={[effect("rain", "Rain")]}
      canvas={null}
      devices={null}
      drag={{ source: null, target: null, point: null, hint: null, lifted: false } as never}
      isLifted={() => false}
      insertAt={null}
      renaming={null}
      renameText=""
      renameProblem={null}
      {...h}
    />
  );
}

function renderList(layers: StackLayer[], h = handlers()) {
  render(listElements(layers, h));
  return h;
}

describe("collapsed inspector sections summarise their values (#746)", () => {
  it("shows the summary beside the heading only while folded", () => {
    const view = render(
      <InspectorSection title="Effect and blend" summary="Rain · Screen · 80%" defaultOpen={false}>
        <p>body</p>
      </InspectorSection>,
    );
    expect(screen.getByText("Rain · Screen · 80%")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Effect and blend" }));
    expect(screen.queryByText("Rain · Screen · 80%")).toBeNull();
    view.unmount();
  });

  it("the inspector folds to a heading that still says the layer's setting", () => {
    render(
      <Inspector
        layer={layer("l1", "Heat")}
        draft={{ id: "stack:Test", name: "Test", layers: [layer("l1", "Heat")] } as never}
        index={1}
        count={1}
        schemas={{ rain: { name: "Rain", properties: [] } as never }}
        effects={[effect("rain", "Rain")]}
        statuses={{}}
        canvas={null}
        devices={null}
        maskProblem={null}
        layerProblem={null}
        onDuplicate={vi.fn()}
        onRemove={vi.fn()}
        onChooseEffect={vi.fn()}
        onBlend={vi.fn()}
        onOpacity={vi.fn()}
        onOpacityCommit={vi.fn()}
        onOpenArea={vi.fn()}
        chooseRef={{ current: null }}
        onChooseEffectOpen={vi.fn()}
        onPropChange={vi.fn()}
        onRemoveMask={vi.fn()}
        onOpenMaskPicker={vi.fn()}
        onMaskEffect={vi.fn()}
        onMaskSource={vi.fn()}
        onMaskInvert={vi.fn()}
        onMaskAmount={vi.fn()}
        onMaskAmountCommit={vi.fn()}
        onMaskProp={vi.fn()}
      />,
    );
    expect(screen.queryByText("Rain · Screen · 80%")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Effect and blend" }));
    expect(screen.getByText("Rain · Screen · 80%")).toBeTruthy();
    // The heading names the damage too: Delete sits apart from Duplicate, behind a divider.
    const actions = document.querySelector(".layer-edit-actions")!;
    expect(actions.querySelector('[aria-hidden="true"]')).toBeTruthy();
    expect(actions.textContent).not.toContain("Rain");
  });
});

describe("layer rows: rename and move are buttons, Delete is not a key (#724, #732, #737)", () => {
  it("prints the arrow keys it means on the grip", () => {
    renderList([layer("l1", "Heat")]);
    const grip = screen.getByRole("button", { name: "Reorder Heat" });
    expect(grip.getAttribute("data-tip")).toContain("Ctrl+↑/↓");
    expect(grip.getAttribute("data-tip")).not.toContain("Γ");
  });

  it("moves a layer with Ctrl+Arrow on its grip, and the bare arrows do not", () => {
    const h = renderList([layer("l1", "Bottom"), layer("l2", "Top")]);
    const grip = screen.getByRole("button", { name: "Reorder Top" });
    fireEvent.keyDown(grip, { key: "ArrowDown" });
    expect(h.onReorder).not.toHaveBeenCalled();
    fireEvent.keyDown(grip, { key: "ArrowDown", ctrlKey: true });
    expect(h.onReorder).toHaveBeenCalledWith("l2", 0);
  });

  it("moves the rows' Tab stop with the layer it reorders", () => {
    const h = handlers();
    const bottom = layer("l1", "Bottom");
    const top = layer("l2", "Top");
    // Drawn top first: Top, then Bottom. The picked layer is Bottom.
    const view = render(listElements([bottom, top], h, "l1"));
    // Tab enters the rows on the picked one (Bottom), then goes on to its grip.
    const stopsRow = document.querySelector<HTMLElement>('.layer-row[data-layer-id="l1"]')!;
    stopsRow.focus();
    screen.getByRole("button", { name: "Reorder Bottom" }).focus();
    const grip = screen.getByRole("button", { name: "Reorder Bottom" });
    fireEvent.keyDown(grip, { key: "ArrowUp", ctrlKey: true });
    expect(h.onReorder).toHaveBeenCalledWith("l1", 1);
    // The page puts the moved layer in its new place.
    view.rerender(listElements([top, bottom], h, "l1"));
    const rows = [...document.querySelectorAll<HTMLElement>(".layer-row")];
    expect(rows.map((row) => row.getAttribute("data-layer-id"))).toEqual(["l1", "l2"]);
    const stops = rows.filter((row) => row.tabIndex === 0);
    expect(stops).toHaveLength(1);
    // The stop is on the layer that moved, not on its neighbour.
    expect(stops[0]!.getAttribute("data-layer-id")).toBe("l1");
  });

  it("keeps one Tab stop on the rows: ArrowDown moves the focus and writes nothing", () => {
    const h = renderList([layer("l1", "Bottom"), layer("l2", "Top")]);
    const rows = [...document.querySelectorAll<HTMLElement>(".layer-row")];
    // Drawn top first: the picked layer (Bottom) holds the Tab stop, Top does not.
    expect(rows.map((row) => row.tabIndex)).toEqual([-1, 0]);
    rows[0]!.focus();
    fireEvent.keyDown(rows[0]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(rows[1]);
    expect(h.onPick).not.toHaveBeenCalled();
    expect(h.onReorder).not.toHaveBeenCalled();
  });

  it("renames from a visible button and from F2 on the focused row", () => {
    const h = renderList([layer("l1", "Heat")]);
    fireEvent.click(screen.getByRole("button", { name: "Rename layer Heat" }));
    expect(h.onBeginRename).toHaveBeenCalledWith(expect.objectContaining({ id: "l1" }));
    const row = document.querySelector<HTMLElement>(".layer-row")!;
    fireEvent.keyDown(row, { key: "F2" });
    expect(h.onBeginRename).toHaveBeenCalledTimes(2);
  });

  it("moves a layer with visible up and down keys, toward the top first", () => {
    const bottom = layer("l1", "Bottom");
    const top = layer("l2", "Top");
    const h = renderList([bottom, top]);
    const up = screen.getByRole("button", { name: "Move Top up" }) as HTMLButtonElement;
    const down = screen.getByRole("button", { name: "Move Top down" }) as HTMLButtonElement;
    expect(up.disabled).toBe(true);
    expect(down.disabled).toBe(false);
    fireEvent.click(down);
    expect(h.onReorder).toHaveBeenCalledWith("l2", 0);
    const bottomUp = screen.getByRole("button", { name: "Move Bottom up" }) as HTMLButtonElement;
    expect(bottomUp.disabled).toBe(false);
    fireEvent.click(bottomUp);
    expect(h.onReorder).toHaveBeenCalledWith("l1", 1);
  });

  it("does not delete the layer when Delete or Backspace lands on the row", () => {
    const h = renderList([layer("l1", "Heat")]);
    const row = document.querySelector<HTMLElement>(".layer-row")!;
    fireEvent.keyDown(row, { key: "Delete" });
    fireEvent.keyDown(row, { key: "Backspace" });
    expect(h.onRemove).not.toHaveBeenCalled();
  });
});

describe("deleting a layer offers Undo where it happened (#737)", () => {
  it("says which layer went and puts it back with the toast's Undo", () => {
    const heat = layer("l1", "Heat");
    const top = layer("l2", "Top");
    const draft = { id: "stack:Test", name: "Test", layers: [heat, top] } as never;
    const setDraft = vi.fn((update: unknown) => {
      void update;
      return 1;
    });
    const pick = vi.fn();
    const mirror = new DraftMirror(draft);
    const { result } = renderHook(() =>
      useStackEdits({
        draft,
        picked: "l1",
        canvas: null,
        draftRef: mirror,
        mounted: { current: true },
        historyMoves: { current: 0 },
        setDraft: setDraft as never,
        pick,
        setSheetOpen: vi.fn(),
        setSchemas: vi.fn(),
      }),
    );
    act(() => result.current.remove("l1"));
    expect(notify).toHaveBeenCalledWith(
      "Layer Heat deleted",
      "info",
      expect.objectContaining({ label: "Undo" }),
    );
    const action = vi.mocked(notify).mock.calls[0]![2] as { label: string; onClick: () => void };
    const afterDelete = (setDraft.mock.calls[0]![0] as (d: never) => never)(draft);
    expect((afterDelete as { layers: StackLayer[] }).layers.map((l) => l.id)).toEqual(["l2"]);
    mirror.write(afterDelete, 1);
    act(() => action.onClick());
    const restore = setDraft.mock.calls[1]![0] as (d: never) => never;
    const restored = restore(afterDelete);
    expect((restored as { layers: StackLayer[] }).layers.map((l) => l.id)).toEqual(["l1", "l2"]);
    expect(pick).toHaveBeenCalledWith("l1");
  });
});

describe("a layer change names its undo step (#737)", () => {
  it("names an area change, an opacity change and a delete", () => {
    const heat = layer("l1", "Heat");
    const draft = { id: "stack:Test", name: "Test", layers: [heat] } as never;
    const setDraft = vi.fn((update: unknown, run?: string, hold?: boolean, label?: string) => {
      void update;
      void run;
      void hold;
      void label;
      return 1;
    });
    const { result } = renderHook(() =>
      useStackEdits({
        draft,
        picked: "l1",
        canvas: null,
        draftRef: new DraftMirror(draft),
        mounted: { current: true },
        historyMoves: { current: 0 },
        setDraft: setDraft as never,
        pick: vi.fn(),
        setSheetOpen: vi.fn(),
        setSchemas: vi.fn(),
      }),
    );
    act(() => result.current.patch("l1", { area: { kind: "canvas" } }));
    expect(setDraft.mock.calls.at(-1)![3]).toBe("area change on Heat");
    act(() => result.current.patch("l1", { opacity: 40 }));
    expect(setDraft.mock.calls.at(-1)![3]).toBe("opacity of Heat");
    act(() => result.current.remove("l1"));
    expect(setDraft.mock.calls.at(-1)![3]).toBe("delete Heat");
  });
});

describe("the library search names its scope and carries its glyph (#746)", () => {
  it("says Search effects on Effects and Search masks on Masks, icon first", () => {
    const { container } = render(
      <Library
        mode="rail"
        effects={[effect("rain", "Rain")]}
        layers={[]}
        problem={null}
        onAdd={vi.fn()}
        onLiftStart={vi.fn()}
        onLiftKey={vi.fn()}
        onWriteCode={vi.fn()}
      />,
    );
    const input = screen.getByRole("searchbox");
    expect(input.getAttribute("placeholder")).toBe("Search effects");
    expect(container.querySelector(".effect-search .effect-search-icon")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "Masks" }));
    expect(input.getAttribute("placeholder")).toBe("Search masks");
  });
});

describe("the name dialog states its rule and keeps its label (#732, #744, #745)", () => {
  it("names the characters up front, in one positive sentence, under a visible label", () => {
    const { container } = render(
      <NameStackDialog
        nameDraft=""
        namingError={null}
        onChange={vi.fn()}
        onEnter={vi.fn()}
        onEscape={vi.fn()}
        onCancel={vi.fn()}
      />,
    );
    const words = container.textContent ?? "";
    expect(words).toContain("Up to 60 characters: letters, digits, spaces, - _ and .");
    expect(words).toContain("Use a name no other effect or stack has.");
    expect(words).not.toContain("is not another effect");
    const label = container.querySelector("label");
    expect(label?.textContent).toContain("Stack name");
    expect(label?.querySelector("input")).toBeTruthy();
    // The commit row puts the affirmative key first, as Windows dialogs do (PW31, #749).
    const foot = container.querySelector(".rd-picker-foot") as HTMLElement;
    const keys = Array.from(foot.querySelectorAll("button")).map((key) => key.textContent?.trim());
    expect(keys).toEqual(["Save", "Cancel"]);
  });

  it("typing a stack name and clicking Cancel saves nothing", () => {
    const onEnter = vi.fn();
    const onCancel = vi.fn();
    render(
      <NameStackDialog
        nameDraft="Sunset"
        namingError={null}
        onChange={vi.fn()}
        onEnter={onEnter}
        onEscape={vi.fn()}
        onCancel={onCancel}
      />,
    );
    const field = screen.getByRole("textbox", { name: "Stack name" });
    fireEvent.change(field, { target: { value: "Sunset glow" } });
    // The browser moves the focus on mousedown, before the click lands: the field blurs first.
    fireEvent.blur(field);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onEnter).not.toHaveBeenCalled();
  });

  it("the preset name box keeps its label while typing", () => {
    const { container } = render(
      <PresetStrip
        builtIn={[]}
        user={[]}
        appliedPreset={null}
        presetProblem={null}
        presetName=""
        onApply={vi.fn()}
        onStartSave={vi.fn()}
        onName={vi.fn()}
        onSave={vi.fn()}
        onEscape={vi.fn()}
      />,
    );
    const label = container.querySelector(".preset-save label");
    expect(label?.textContent).toContain("Preset name");
    expect(label?.querySelector("input")).toBeTruthy();
    // Folded, the Presets heading still says what is applied (#746).
    fireEvent.click(screen.getByRole("button", { name: "Presets" }));
    expect(container.querySelector(".rd-section-head")?.textContent).toContain("Custom values");
  });
});

describe("the choose-effect list says loading, empty and failed apart (#734)", () => {
  const anchor = { current: null } as never;

  it("says it is loading while the list is null and no error stands", () => {
    patchSnap({ effects: null, effectsError: null });
    render(
      <ChooseEffectPopover anchor={anchor} open effects={null} pickedEffect="rain" html={0} onChoose={vi.fn()} onClose={vi.fn()} />,
    );
    expect(screen.getByText("Loading effects")).toBeTruthy();
    expect(document.querySelector(".skeleton-line")).toBeTruthy();
  });

  it("says no effects match when an empty list arrives", () => {
    render(
      <ChooseEffectPopover anchor={anchor} open effects={[]} pickedEffect="rain" html={0} onChoose={vi.fn()} onClose={vi.fn()} />,
    );
    expect(screen.getByText("No effects match")).toBeTruthy();
  });

  it("names the failure and offers Retry when the list could not be read", () => {
    patchSnap({ effects: null, effectsError: "could not read the effects" });
    render(
      <ChooseEffectPopover anchor={anchor} open effects={null} pickedEffect="rain" html={0} onChoose={vi.fn()} onClose={vi.fn()} />,
    );
    expect(screen.getByText("The effect list could not be read")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Retry|Try again/ })).toBeTruthy();
  });
});

const deskCanvas: GroupCanvas = {
  id: "all",
  name: "All lights",
  mode: "collective" as GroupCanvas["mode"],
  deviceIds: ["dev1"],
  lights: [
    {
      id: "l1",
      label: "Strip",
      device_id: "dev1",
      zone_index: 0,
      arrangement: "strip" as never,
      reversed: false,
      box: { x: 10, y: 10, width: 100, height: 50 },
      leds: [],
    },
  ],
};

const deskDevices = [{ id: "dev1", name: "Strip" }] as never;

function renderPicker(area: StackLayer["area"], onUse = vi.fn()) {
  const heat = layer("l1", "Heat", { area });
  const view = render(
    <StackAreaPicker layer={heat} canvas={deskCanvas} devices={deskDevices} onUse={onUse} onClose={vi.fn()} />,
  );
  const svg = view.container.querySelector<SVGSVGElement>("svg.rd-desk")!;
  vi.spyOn(svg, "getBoundingClientRect").mockReturnValue({
    x: 0, y: 0, left: 0, top: 0, right: 640, bottom: 400, width: 640, height: 400, toJSON: () => ({}),
  } as DOMRect);
  return { ...view, svg, onUse };
}

// The desk is mocked at 640 x 400 css pixels, so one canvas unit is two pixels.
const px = (u: number) => u * 2;
const press = { pointerId: 1, pointerType: "mouse", buttons: 1 };

function deskDrag(svg: SVGSVGElement, from: [number, number], to: [number, number], extra: object = {}) {
  act(() => {
    fireEvent.pointerDown(svg, { ...press, clientX: from[0], clientY: from[1] });
    fireEvent.pointerMove(svg, { ...press, clientX: to[0], clientY: to[1], ...extra });
    fireEvent.pointerUp(svg, { ...press, buttons: 0, clientX: to[0], clientY: to[1] });
  });
}

describe("the area picker answers the desk in any mode (#742)", () => {
  it("a drag on the desk in Whole canvas mode draws a rectangle and switches to it", () => {
    const { svg, container } = renderPicker({ kind: "canvas" });
    deskDrag(svg, [px(20), px(20)], [px(80), px(60)]);
    expect(screen.getByRole("radio", { name: "Rectangle" }).getAttribute("aria-checked")).toBe("true");
    expect(container.textContent).toContain("Rectangle 60 × 40");
    expect(screen.getByRole("button", { name: /Use this area/ })).toBeTruthy();
    // The commit row puts the affirmative key first, as Windows dialogs do (PW31, #749).
    const foot = container.querySelector(".rd-picker-foot") as HTMLElement;
    const keys = Array.from(foot.querySelectorAll("button")).map((key) => key.textContent?.trim());
    expect(keys).toEqual(["Use this area", "Cancel"]);
  });

  it("a plain click on a device in Whole canvas mode picks that device", () => {
    const { svg } = renderPicker({ kind: "canvas" });
    act(() => {
      fireEvent.pointerDown(svg, { ...press, clientX: px(50), clientY: px(30) });
      fireEvent.pointerUp(svg, { ...press, buttons: 0, clientX: px(50), clientY: px(30) });
    });
    expect(screen.getByRole("radio", { name: "Device" }).getAttribute("aria-checked")).toBe("true");
  });

  it("dragging inside the rectangle moves it, and a corner resizes it (#742)", () => {
    const { svg, container } = renderPicker({ kind: "rect", x: 16, y: 150, width: 110, height: 46 });
    deskDrag(svg, [px(71), px(173)], [px(71) + 40, px(173) - 20]);
    expect(container.textContent).toContain("x 36, y 140");
    // The south-east corner now sits at (146, 186): pulling it back shrinks the box in place.
    deskDrag(svg, [px(146), px(186)], [px(126), px(176)]);
    expect(container.textContent).toContain("x 36, y 140");
    expect(container.textContent).toContain("Rectangle 90 × 36");
  });
});

describe("the area picker rectangle by keyboard and number (#724)", () => {
  it("seeds a rectangle on switching, then arrows move it and Shift+arrows resize it", () => {
    const { svg, container } = renderPicker({ kind: "canvas" });
    fireEvent.click(screen.getByRole("radio", { name: "Rectangle" }));
    expect(container.textContent).toContain("Rectangle");
    act(() => {
      fireEvent.keyDown(svg, { key: "ArrowRight" });
      fireEvent.keyDown(svg, { key: "ArrowDown" });
    });
    const moved = container.querySelector(".rd-picker-readout")?.textContent ?? "";
    expect(moved).toContain("Rectangle 120 × 80");
    act(() => {
      fireEvent.keyDown(svg, { key: "ArrowRight", shiftKey: true });
    });
    expect(container.querySelector(".rd-picker-readout")?.textContent ?? "").toContain("Rectangle 121 × 80");
  });

  it("sets X, Y, width and height from number fields under the desk", () => {
    renderPicker({ kind: "rect", x: 16, y: 150, width: 110, height: 46 });
    const readout = () => document.querySelector(".rd-picker-readout")?.textContent ?? "";
    const x = screen.getByRole("textbox", { name: "Rectangle X" });
    fireEvent.change(x, { target: { value: "30" } });
    fireEvent.blur(x);
    expect(readout()).toContain("x 30, y 150");
    const w = screen.getByRole("textbox", { name: "Rectangle width" });
    fireEvent.change(w, { target: { value: "90" } });
    fireEvent.blur(w);
    expect(readout()).toContain("Rectangle 90 × 46");
  });
});

describe("the mask chip's phone hit bands (#725)", () => {
  const css = readFileSync(resolve(process.cwd(), "src/views/effects/LayerList.module.css"), "utf8").replace(
    /\/\*[\s\S]*?\*\//g,
    "",
  );

  it("gives the thumb a 24px band and keeps the x's band off it at 480px and under", () => {
    const at = css.indexOf("@media (max-width: 480px)");
    expect(at).toBeGreaterThan(-1);
    const block = css.slice(at);
    expect(block).toMatch(/\.rd-mask-chip\)\s*\{[^}]*gap:\s*8px/);
    expect(block).toMatch(/\.thumb\)\s*\{[^}]*width:\s*24px/);
    expect(block).toMatch(/\.rd-mask-chip-x\)::before\s*\{[^}]*right:\s*-4px/);
  });
});

describe("a refused layer (#798)", () => {
  it.each([
    [{ inspector: false, list: false }, 1],
    [{ inspector: true, list: true }, 0],
  ])("is also a note only when its line is off screen (%o)", (shown, notes) => {
    vi.mocked(notify).mockClear();
    const full = Array.from({ length: 8 }, (_, i) => ({ id: `l${i}`, name: `L${i}`, effect: "solid" }));
    const draft = { id: "stack:s", layers: full } as never;
    const { result } = renderHook(() =>
      useStackEdits({
        shown,
        draft,
        picked: "l1",
        canvas: null,
        draftRef: new DraftMirror(draft),
        mounted: { current: true },
        historyMoves: { current: 0 },
        setDraft: vi.fn() as never,
        pick: vi.fn(),
        setSheetOpen: vi.fn(),
        setSchemas: vi.fn(),
      }),
    );
    act(() => result.current.duplicate("l1"));
    expect(result.current.layerProblem).toBe("A stack holds 8 layers");
    expect(notify).toHaveBeenCalledTimes(notes);
  });
});
