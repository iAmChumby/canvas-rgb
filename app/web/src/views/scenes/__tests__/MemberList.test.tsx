import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The devices in one group: the drag previews its order and saves once on release, Escape calls
// it off, the row's own keys move it with a click, and an away device says so on its row.

import { MemberList } from "@/views/scenes/MemberList";
import type { LightView } from "@/proto/LightView";
import type { Scene } from "@/proto/Scene";
import type { UseScene } from "@/views/scenes/useScene";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// jsdom has no PointerEvent; a MouseEvent carries clientY just as well.
if (!("PointerEvent" in window)) {
  class PE extends MouseEvent {
    pointerId: number;
    pointerType: string;
    constructor(type: string, init: PointerEventInit = {}) {
      super(type, init);
      this.pointerId = init.pointerId ?? 1;
      this.pointerType = init.pointerType ?? "mouse";
    }
  }
  (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
}

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});

const light = (id: string, label: string, connected = true): LightView => ({
  light: { id, device_id: `dev-${id}`, zone_index: 0, arrangement: "strip", reversed: false },
  led_count: 10,
  connected,
  label,
});

const LIGHTS = [light("a", "Strip A"), light("b", "Strip B", false), light("c", "Strip C")];

/** The list with its rows laid out 40 px apart, as a browser would: jsdom measures nothing. */
function setup(members = ["a", "b", "c"]) {
  const edits: { members: string[]; label: string }[] = [];
  const scene: Scene = {
    id: "sc",
    name: "Gaming",
    rev: 1,
    groups: [
      {
        id: "g1",
        name: "Case",
        members: [...members],
        plays: { type: "off" },
        mode: "flow_across",
        brightness: 100,
      },
    ],
  };
  const use = {
    scene,
    states: [],
    edit: (change: (draft: Scene) => void, label: string) => {
      const draft = structuredClone(scene);
      change(draft);
      edits.push({ members: draft.groups[0]?.members ?? [], label });
    },
    undo: vi.fn(),
  } as unknown as UseScene;
  render(<MemberList groupId="g1" lights={LIGHTS} use={use} />);
  const rows = [...document.querySelectorAll<HTMLElement>("[data-member]")];
  rows.forEach((row, i) => {
    row.getBoundingClientRect = () =>
      ({
        top: i * 40,
        bottom: i * 40 + 40,
        height: 40,
        left: 0,
        right: 400,
        width: 400,
        x: 0,
        y: i * 40,
        toJSON: () => ({}),
      }) as DOMRect;
  });
  return { edits, rows, scene };
}

const order = () =>
  [...document.querySelectorAll<HTMLElement>("[data-member]")].map((r) => r.getAttribute("data-member"));

afterEach(() => {
  cleanup();
});

describe("the devices in a group", () => {
  it("a press that travels less than the drag threshold does not reorder", () => {
    const { edits, rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 58 });
    // Three pixels crosses the next row's middle, below the usual lift threshold.
    fireEvent.pointerMove(window, { pointerId: 1, buttons: 1, clientY: 61 });
    fireEvent.pointerUp(window, { pointerId: 1 });
    expect(order()).toEqual(["a", "b", "c"]);
    expect(edits).toHaveLength(0);
  });

  it("a drag that comes back to where it started leaves the order as it was", () => {
    const { edits, rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 58 });
    fireEvent.pointerMove(window, { pointerId: 1, buttons: 1, clientY: 66 });
    expect(order()).toEqual(["b", "a", "c"]);
    fireEvent.pointerMove(window, { pointerId: 1, buttons: 1, clientY: 57 });
    expect(order()).toEqual(["a", "b", "c"]);
    fireEvent.pointerUp(window, { pointerId: 1 });
    expect(edits).toHaveLength(0);
  });

  it("a drag whose buttons let go before release does not strand the order", () => {
    const { edits, rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 10 });
    fireEvent.pointerMove(window, { pointerId: 1, buttons: 1, clientY: 110 });
    expect(order()).toEqual(["b", "c", "a"]);
    fireEvent.pointerMove(window, { pointerId: 1, buttons: 0, clientY: 110 });
    expect(order()).toEqual(["a", "b", "c"]);
    fireEvent.pointerUp(window, { pointerId: 1 });
    expect(edits).toHaveLength(0);
  });

  it("Ctrl+ArrowDown announces the device's new place", () => {
    const { rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.keyDown(grip, { key: "ArrowDown", ctrlKey: true });
    expect(screen.getByRole("status").textContent).toContain("Strip A");
    expect(screen.getByRole("status").textContent).toContain("position 2 of 3");
  });

  it("a drag across rows is one change, saved on release", () => {
    const { edits, rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 10 });
    // The pointer crosses into the third row: the list previews it, and nothing is written.
    fireEvent.pointerMove(window, { pointerId: 1, clientY: 110, buttons: 1 });
    expect(order()).toEqual(["b", "c", "a"]);
    expect(edits).toHaveLength(0);
    fireEvent.pointerUp(window, { pointerId: 1 });
    // One undoable change, with the order the drag ended on.
    expect(edits).toEqual([{ members: ["b", "c", "a"], label: "Move a device in its group" }]);
  });

  it("Escape calls the drag off: the order goes back and nothing is saved", () => {
    const { edits, rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 10 });
    fireEvent.pointerMove(window, { pointerId: 1, clientY: 110, buttons: 1 });
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.pointerUp(window, { pointerId: 1 });
    expect(edits).toHaveLength(0);
    expect(order()).toEqual(["a", "b", "c"]);
  });

  it("a device moves one place with a click, not only with a drag", () => {
    const { edits, rows } = setup();
    const first = rows[0] as HTMLElement;
    expect((within(first).getByRole("button", { name: "Move Strip A up" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(within(first).getByRole("button", { name: "Move Strip A down" }));
    expect(edits).toEqual([{ members: ["b", "a", "c"], label: "Move a device in its group" }]);
  });

  it("a click on the grip changes nothing: it is a handle, not a key", () => {
    const { edits, rows } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.click(grip);
    // No write and no preview: the dead click is gone rather than kept as a no-op.
    expect(edits).toHaveLength(0);
    expect(order()).toEqual(["a", "b", "c"]);
    // It is a handle, not a key: no key's pressed look (the .ibtn fold) and no pressed state.
    expect(grip.className).not.toContain("ibtn");
    expect(grip.getAttribute("aria-pressed")).toBeNull();
  });

  it("a device that is not connected says so on its own row", () => {
    const { rows } = setup();
    expect(rows[1]?.textContent).toContain("not connected");
    expect(rows[0]?.textContent).not.toContain("not connected");
  });

  it("a second pointer neither takes the drag nor ends it", () => {
    const { rows } = setup();
    const gripA = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(gripA, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 10 });
    fireEvent.pointerMove(window, { pointerId: 1, clientY: 70, buttons: 1 });
    expect(order()).toEqual(["b", "a", "c"]);
    // A second pointer presses another row's grip: the held device does not change.
    const rowB = document.querySelector<HTMLElement>('[data-member="b"]') as HTMLElement;
    fireEvent.pointerDown(within(rowB).getByRole("button", { name: "Move Strip B" }), {
      pointerType: "mouse",
      pointerId: 2,
      button: 0,
      clientY: 50,
    });
    expect(document.querySelector<HTMLElement>('[data-member="a"]')?.getAttribute("data-held")).toBe("true");
    expect(rowB.getAttribute("data-held")).toBeNull();
    // Its release is not the drag's end: the first pointer still moves the order.
    fireEvent.pointerUp(window, { pointerId: 2 });
    fireEvent.pointerMove(window, { pointerId: 1, clientY: 110, buttons: 1 });
    expect(order()).toEqual(["b", "c", "a"]);
    fireEvent.pointerUp(window, { pointerId: 1 });
  });

  it("a release applies the drag's order to the members that are there now", () => {
    const { edits, rows, scene } = setup();
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 10 });
    fireEvent.pointerMove(window, { pointerId: 1, clientY: 110, buttons: 1 });
    // Another window took b out and added d while the drag lasted.
    const group = scene.groups[0];
    if (!group) throw new Error("the test scene lost its group");
    group.members = ["a", "c", "d"];
    fireEvent.pointerUp(window, { pointerId: 1 });
    // b stays gone, d keeps its place, and a and c take the drag's order around them.
    expect(edits).toEqual([{ members: ["c", "a", "d"], label: "Move a device in its group" }]);
  });

  it("the focus moves to the grip when a Move key is about to be disabled", () => {
    setup();
    const rowB = document.querySelector<HTMLElement>('[data-member="b"]') as HTMLElement;
    const down = within(rowB).getByRole("button", { name: "Move Strip B down" });
    down.focus();
    // b is second of three: one press down makes it last, and its down key disabled.
    fireEvent.click(down);
    expect(document.activeElement).toBe(rowB.querySelector("button"));
  });

  it("the drag's listeners are taken off when the list goes", () => {
    const { rows } = setup();
    const removed = vi.spyOn(window, "removeEventListener");
    const grip = within(rows[0] as HTMLElement).getByRole("button", { name: "Move Strip A" });
    fireEvent.pointerDown(grip, { pointerType: "mouse", pointerId: 1, button: 0, clientY: 10 });
    cleanup();
    const kinds = removed.mock.calls.map((call) => call[0]);
    expect(kinds).toContain("pointermove");
    expect(kinds).toContain("keydown");
    removed.mockRestore();
  });
});
