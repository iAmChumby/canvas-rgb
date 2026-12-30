import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// The picker a group opens to choose what it plays.
//
// Highlighting an entry previews it on the group's lights. The preview is not a change the owner
// made: closing the picker puts the old effect back, and the undo stack never held it.

const { api } = vi.hoisted(() => ({
  api: {
    scenes: {
      list: vi.fn(),
      create: vi.fn(),
      put: vi.fn(),
      remove: vi.fn(),
      setActive: vi.fn(),
      patchGroupProps: vi.fn(),
      putGroupBrightness: vi.fn(),
    },
    lights: { list: vi.fn(), patch: vi.fn(), flash: vi.fn() },
    effect: vi.fn(),
    stacks: vi.fn(),
    createPreset: vi.fn(),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/components/Notify", () => ({ notify: vi.fn(), dismissNotification: vi.fn() }));

import { patchSnap } from "@/lib/store";
import { DEMO_LIGHTS } from "@/lib/fixtures";
import { htmlLimitSentence, SCENE_HTML_MAX } from "@/lib/htmlLimit";
import { effectDetail, EffectPicker, useEffectDetail } from "@/views/scenes/EffectPicker";
import { useScene } from "@/views/scenes/useScene";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { LightView } from "@/proto/LightView";
import type { Scene } from "@/proto/Scene";
import type { ScenesResponse } from "@/proto/ScenesResponse";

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

const FIRST = DEMO_LIGHTS[0];

/** The scene the fake daemon holds. `html` is how many OTHER groups play an HTML effect. */
function scene(html: number): Scene {
  const groups: Scene["groups"] = [
    {
      id: "g-one",
      name: "One device",
      members: [FIRST?.light.id ?? ""],
      plays: { type: "effect", effect: "aurora", props: {} },
      mode: "flow_across",
      brightness: 100,
    },
    {
      id: "g-two",
      name: "Other",
      members: [],
      plays: html > 0 ? { type: "effect", effect: "html:sample", props: {} } : { type: "off" },
      mode: "flow_across",
      brightness: 100,
    },
  ];
  // The limit is two: a second other group is what makes the picker refuse a third runtime.
  if (html > 1) {
    groups.push({
      id: "g-three",
      name: "Third",
      members: [],
      plays: { type: "effect", effect: "html:sample", props: {} },
      mode: "flow_across",
      brightness: 100,
    });
  }
  return { id: "gaming", name: "Gaming", rev: 7, groups };
}

function answer(html = 0): ScenesResponse {
  const s = scene(html);
  return {
    active: s.id,
    scenes: [s],
    group_states: s.groups.map((g) => ({ id: g.id, failed: null, fits: [] })),
  };
}

/** A scene whose other group plays a stack: the scene names it by id, so its layers come from
 *  `GET /stacks`. */
function stacked(): ScenesResponse {
  const s = scene(0);
  s.groups[1]!.plays = { type: "effect", effect: "stack:Twice", props: {} };
  return {
    active: s.id,
    scenes: [s],
    group_states: s.groups.map((g) => ({ id: g.id, failed: null, fits: [] })),
  };
}

/** The same stack, but the scene names it by its bare name, in another case and with spaces. */
function stackedByName(): ScenesResponse {
  const s = scene(0);
  s.groups[1]!.plays = { type: "effect", effect: "  twice ", props: {} };
  return {
    active: s.id,
    scenes: [s],
    group_states: s.groups.map((g) => ({ id: g.id, failed: null, fits: [] })),
  };
}

const DETAIL: EffectDetail = {
  schema: {
    id: "fire",
    name: "Fire",
    description: "",
    needs: { screen: false, audio: false },
    properties: [{ key: "heat", label: "Heat", kind: { type: "number", min: 0, max: 10, step: 1, default: 5 } }],
    presets: [],
  },
  favorite: false,
  user_presets: [],
  props: { heat: { type: "number", value: 5 } },
};

const EFFECTS: EffectSummary[] = [
  { id: "aurora", name: "Aurora", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
  { id: "fire", name: "Fire", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
  { id: "html:sample", name: "Sample", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
  { id: "late-effect", name: "Late", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
  // Two patterns (0.16.0): one built on the fans the group holds, one built on a smaller ring.
  {
    id: "pattern:Front fans",
    name: "Front fans",
    description: "Pattern, ring of 40",
    needs: { screen: false, audio: false },
    favorite: false,
    kind: "pattern",
    built_on: { led_count: 40, arrangement: "ring" },
  },
  {
    id: "pattern:Intake",
    name: "Intake",
    description: "Pattern, ring of 12",
    needs: { screen: false, audio: false },
    favorite: false,
    kind: "pattern",
    built_on: { led_count: 12, arrangement: "ring" },
  },
];

/** A stack the picker must count by its HTML slots, not as one effect. */
const HEAVY: EffectSummary = {
  id: "stack:Heavy",
  name: "Heavy",
  description: "",
  needs: { screen: false, audio: false },
  favorite: false,
  kind: "canvas",
};

/** A light as the daemon lists it: `leds` LEDs of a device, in `arrangement`. */
function light(id: string, label: string, leds: number, arrangement: LightView["light"]["arrangement"]): LightView {
  return {
    light: { id, device_id: id.split("#")[0] ?? id, zone_index: 0, arrangement, reversed: false },
    led_count: leds,
    connected: true,
    label,
  };
}

const FAN_A = light("demo:fan-a#z0", "Front fan 1", 40, "ring");
const FAN_B = light("demo:fan-b#z0", "Front fan 2", 40, "ring");

/** A scene whose one group holds two rings of 40: a ring of 40 fits it, a ring of 12 stretches both. */
function fanScene(): ScenesResponse {
  const s: Scene = {
    id: "gaming",
    name: "Gaming",
    rev: 7,
    groups: [
      {
        id: "g-fans",
        name: "Front fans",
        members: [FAN_A.light.id, FAN_B.light.id],
        plays: { type: "effect", effect: "aurora", props: {} },
        mode: "flow_across",
        brightness: 100,
      },
    ],
  };
  return { active: s.id, scenes: [s], group_states: [{ id: "g-fans", failed: null, fits: [] }] };
}

/** Serves the two-fan scene to the page and to the store, as the daemon would. */
function serveFans(): void {
  const answer = fanScene();
  api.scenes.list.mockResolvedValue(clone(answer));
  api.lights.list.mockResolvedValue({ lights: clone([FAN_A, FAN_B]) });
  patchSnap({
    scenes: clone(answer),
    scenesError: null,
    lights: clone([FAN_A, FAN_B]),
    lightsError: null,
    effects: EFFECTS,
  });
}

let serverRev = 7;

beforeEach(() => {
  for (const group of Object.values(api.scenes)) group.mockReset();
  for (const fn of Object.values(api.lights)) fn.mockReset();
  api.effect.mockReset();
  api.stacks.mockReset();
  serverRev = 7;
  api.scenes.list.mockResolvedValue(answer());
  api.stacks.mockResolvedValue({ stacks: [] });
  api.scenes.put.mockImplementation(
    async (_id: string, body: { scene: Scene; expected_rev: number }) => {
      serverRev = body.expected_rev + 1;
      return { ...body.scene, rev: serverRev };
    },
  );
  api.lights.list.mockResolvedValue({ lights: clone(DEMO_LIGHTS) });
  api.effect.mockResolvedValue(clone(DETAIL));
  patchSnap({
    scenes: answer(),
    scenesError: null,
    lights: clone(DEMO_LIGHTS),
    lightsError: null,
    effects: EFFECTS,
  });
});

afterEach(() => {
  cleanup();
});

/** The hook the picker is given, and the last of it, so a test can look at the undo stack. */
let latest: ReturnType<typeof useScene> | null = null;
const take = (use: ReturnType<typeof useScene>) => {
  latest = use;
};

function Harness({ groupId = "g-one" }: { groupId?: string }) {
  const use = useScene();
  useEffect(() => {
    take(use);
  }, [use]);
  return <EffectPicker groupId={groupId} use={use} onClose={() => {}} />;
}

/** What the last whole-scene write carried for the group. */
function lastPlays(groupId = "g-one"): { type: string; effect?: string } | null {
  const call = api.scenes.put.mock.calls.at(-1);
  if (!call) return null;
  const body = call[1] as { scene: Scene };
  const group = body.scene.groups.find((g) => g.id === groupId);
  return group?.plays.type === "effect"
    ? { type: "effect", effect: group.plays.effect }
    : { type: "off" };
}

describe("the effect picker", () => {
  it("a tile that arrives under a resting pointer previews nothing until the pointer moves", async () => {
    render(<Harness />);
    const tile = await screen.findByRole("button", { name: /Fire/ });
    const at = (x: number) => ({ clientX: x, clientY: 40, bubbles: true });
    // The pointer rests where a menu was; the menu goes and the tile is under it.
    window.dispatchEvent(new MouseEvent("pointermove", at(300)));
    tile.dispatchEvent(new MouseEvent("pointerover", at(300)));
    await new Promise((r) => setTimeout(r, 50));
    expect(lastPlays()).not.toEqual({ type: "effect", effect: "fire" });
    act(() => void tile.dispatchEvent(new MouseEvent("pointermove", at(301))));
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
  });

  it("highlighting an effect previews it and closing restores the old one", async () => {
    const view = render(<Harness />);
    const tile = await screen.findByRole("button", { name: /Fire/ });
    fireEvent.pointerEnter(tile);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
    // The picker goes: the way out is the sheet's own (Escape, the scrim, the back key) or the
    // popover's (Escape, a click outside). Every one of them unmounts the picker, and the picker
    // puts the old effect back when it goes.
    view.unmount();
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "aurora" }));
  });

  it("a preview is not on the undo stack: the owner's own choice is", async () => {
    render(<Harness />);
    const tile = await screen.findByRole("button", { name: /Fire/ });
    fireEvent.pointerEnter(tile);
    await waitFor(() => expect(api.scenes.put).toHaveBeenCalled());
    // The preview went to the daemon, but it is not a change the owner made.
    expect(latest?.canUndo).toBe(false);
    fireEvent.click(tile);
    await waitFor(() => expect(latest?.canUndo).toBe(true));
    expect(lastPlays()).toEqual({ type: "effect", effect: "fire" });
  });

  it("moving the focus down the list writes nothing until the preview is asked for (#723)", async () => {
    render(<Harness />);
    const fire = await screen.findByRole("button", { name: /^Fire/ });
    // Tab lands on a row: that is looking, not choosing, and it must not touch the lights.
    fireEvent.focus(fire);
    expect(api.scenes.put).not.toHaveBeenCalled();
    // The owner asks the keyboard to preview as it moves: now a focus change is a preview.
    fireEvent.click(screen.getByRole("button", { name: "Preview as I move" }));
    fireEvent.focus(fire);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
    // Asking again puts the group's own effect back: the preview was never a change.
    fireEvent.click(screen.getByRole("button", { name: "Preview as I move" }));
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "aurora" }));
  });

  it("a preview that lands after the picker closed writes nothing", async () => {
    // The effect's detail is on its way; the picker closes before it comes back.
    let answerDetail: (detail: EffectDetail) => void = () => undefined;
    api.effect.mockImplementation(
      () =>
        new Promise<EffectDetail>((resolve) => {
          answerDetail = resolve;
        }),
    );
    const view = render(<Harness />);
    const tile = await screen.findByRole("button", { name: /Late/ });
    fireEvent.pointerEnter(tile);
    view.unmount();
    await act(async () => {
      answerDetail(clone(DETAIL));
      await Promise.resolve();
    });
    // The late preview belongs to a picture nobody wants: nothing was written.
    expect(api.scenes.put).not.toHaveBeenCalled();
  });

  it("an HTML effect cannot be chosen when the scene's two runtimes are taken, and says why", async () => {
    patchSnap({ scenes: answer(2) });
    api.scenes.list.mockResolvedValue(answer(2));
    render(<Harness />);
    const html = await screen.findByRole("button", { name: /Sample/ });
    expect(html.getAttribute("aria-disabled")).toBe("true");
    // The row says it in a few words that fit; the daemon's sentence is under the list, not in a
    // hover (#882).
    expect(within(html).getByText("2 HTML already").hasAttribute("data-tip")).toBe(false);
    // Pointing at the row puts the whole sentence on the line under the list, and leaving it
    // gives the line back.
    expect(screen.queryByText(htmlLimitSentence(3))).toBeNull();
    fireEvent.pointerEnter(html);
    expect(screen.getByText(htmlLimitSentence(3)).getAttribute("data-why")).toBe("true");
    fireEvent.pointerLeave(html);
    expect(screen.queryByText(htmlLimitSentence(3))).toBeNull();
    // The keyboard gets the same line.
    fireEvent.focus(html);
    expect(screen.getByText(htmlLimitSentence(3))).toBeTruthy();
    fireEvent.blur(html);
    expect(screen.queryByText(htmlLimitSentence(3))).toBeNull();
    // Clicking it does nothing at all: no preview and no choice. Nothing is written, proved
    // without a wait: the one allowed action after the blocked click writes once, and that write
    // is the highlight of Fire, not the blocked row.
    fireEvent.click(html);
    fireEvent.pointerEnter(screen.getByRole("button", { name: /^Fire/ }));
    await waitFor(() => expect(api.scenes.put).toHaveBeenCalledTimes(1));
    expect(lastPlays()).toEqual({ type: "effect", effect: "fire" });
  });

  it("a second HTML effect can be chosen beside one", async () => {
    patchSnap({ scenes: answer(1) });
    api.scenes.list.mockResolvedValue(answer(1));
    render(<Harness />);
    // One other group plays an HTML effect: the scene's second slot is this one's.
    const html = await screen.findByRole("button", { name: /Sample/ });
    expect(html.getAttribute("aria-disabled")).toBeNull();
    expect(within(html).queryByText(/HTML already/)).toBeNull();
    fireEvent.click(html);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "html:sample" }));
  });

  it("a stack with two HTML layers takes both runtimes, and blocks an HTML effect", async () => {
    patchSnap({ scenes: stacked() });
    api.scenes.list.mockResolvedValue(stacked());
    // The scene names the stack by id only: the picker reads its layers from the stacks route.
    api.stacks.mockResolvedValue({
      stacks: [
        { id: "stack:Twice", name: "Twice", layers: 2, html_layers: SCENE_HTML_MAX, missing: [] },
      ],
    });
    render(<Harness groupId="g-one" />);
    const html = await screen.findByRole("button", { name: /Sample/ });
    await waitFor(() => expect(html.getAttribute("aria-disabled")).toBe("true"));
    fireEvent.pointerEnter(html);
    expect(screen.getByText(htmlLimitSentence(SCENE_HTML_MAX + 1))).toBeTruthy();
  });

  it("a stack with one layer and an HTML mask takes both runtimes, as the daemon counts them", async () => {
    patchSnap({ scenes: stacked() });
    api.scenes.list.mockResolvedValue(stacked());
    // One layer whose effect and mask are both HTML: the daemon counts two slots, and the stacks
    // route reports that number as `html_layers`. The picker must count the number, not the layers.
    api.stacks.mockResolvedValue({
      stacks: [
        { id: "stack:Twice", name: "Twice", layers: 1, html_layers: SCENE_HTML_MAX, missing: [] },
      ],
    });
    render(<Harness groupId="g-one" />);
    const html = await screen.findByRole("button", { name: /Sample/ });
    await waitFor(() => expect(html.getAttribute("aria-disabled")).toBe("true"));
    fireEvent.pointerEnter(html);
    expect(screen.getByText(htmlLimitSentence(SCENE_HTML_MAX + 1))).toBeTruthy();
  });

  it("a stack that takes two runtimes is counted as two, and blocked like an HTML effect", async () => {
    // One other group plays an HTML effect, so one runtime is taken; this stack would take the
    // second and a third. It is refused in the picker, not only at save.
    patchSnap({ scenes: answer(1), effects: [...EFFECTS, HEAVY] });
    api.scenes.list.mockResolvedValue(answer(1));
    api.stacks.mockResolvedValue({
      stacks: [{ id: "stack:Heavy", name: "Heavy", layers: 2, html_layers: 2, missing: [] }],
    });
    render(<Harness groupId="g-one" />);
    const heavy = await screen.findByRole("button", { name: /Heavy/ });
    // Wait for the stacks answer: the row is blocked while its slots are unknown too.
    const note = await within(heavy).findByText("1 HTML already");
    expect(heavy.getAttribute("aria-disabled")).toBe("true");
    // The sentence counts every slot it would take, not "one more".
    expect(note.textContent).toContain("1 HTML already");
    fireEvent.pointerEnter(heavy);
    expect(screen.getByText(htmlLimitSentence(3))).toBeTruthy();
  });

  it("a stack named by name, in another case, still takes its slots", async () => {
    patchSnap({ scenes: stackedByName() });
    api.scenes.list.mockResolvedValue(stackedByName());
    api.stacks.mockResolvedValue({
      stacks: [{ id: "stack:Twice", name: "Twice", layers: 2, html_layers: SCENE_HTML_MAX, missing: [] }],
    });
    render(<Harness groupId="g-one" />);
    // The scene holds "  twice ", the saved stack is "stack:Twice"/"Twice": the daemon matches
    // it, so the picker counts its two slots and refuses a third HTML effect.
    const html = await screen.findByRole("button", { name: /Sample/ });
    await waitFor(() => expect(html.getAttribute("aria-disabled")).toBe("true"));
    fireEvent.pointerEnter(html);
    expect(screen.getByText(htmlLimitSentence(SCENE_HTML_MAX + 1))).toBeTruthy();
  });

  it("a stack whose slots are unread is blocked, and a failed read is shown with a retry", async () => {
    patchSnap({ scenes: answer(0), effects: [...EFFECTS, HEAVY] });
    api.scenes.list.mockResolvedValue(answer(0));
    let refuseStacks: (why: unknown) => void = () => {};
    api.stacks.mockImplementation(
      () =>
        new Promise((_resolve, refuse) => {
          refuseStacks = refuse;
        }),
    );
    render(<Harness groupId="g-one" />);
    const heavy = await screen.findByRole("button", { name: /Heavy/ });
    // Unknown is not zero: the row cannot be chosen while its slots are unread.
    expect(heavy.getAttribute("aria-disabled")).toBe("true");
    expect(within(heavy).getByText("Checking HTML use")).toBeTruthy();
    fireEvent.click(heavy);
    expect(heavy.getAttribute("aria-pressed")).toBe("false");
    // The read fails: the picker says so through the error anatomy, and the row stays blocked.
    await act(async () => refuseStacks(new Error("The lights service did not answer.")));
    expect(await screen.findByText(/The HTML use could not be checked/)).toBeTruthy();
    expect(heavy.getAttribute("aria-disabled")).toBe("true");
    expect(within(heavy).getByText(/HTML use unknown/)).toBeTruthy();
    // Retry asks the route again.
    const asked = api.stacks.mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(api.stacks.mock.calls.length).toBe(asked + 1));
  });

  it("an HTML choice waits while a stack the scene uses is unread", async () => {
    patchSnap({ scenes: stacked() });
    api.scenes.list.mockResolvedValue(stacked());
    let refuseStacks: (why: unknown) => void = () => {};
    api.stacks.mockImplementation(
      () =>
        new Promise((_resolve, refuse) => {
          refuseStacks = refuse;
        }),
    );
    render(<Harness groupId="g-one" />);
    const html = await screen.findByRole("button", { name: /Sample/ });
    // The other group plays a stack whose slots are unread: the scene's total is unknown, so
    // an HTML choice is not counted from a zero.
    expect(html.getAttribute("aria-disabled")).toBe("true");
    expect(within(html).getByText("Checking HTML use")).toBeTruthy();
    // A row that uses no HTML stays open.
    expect(screen.getByRole("button", { name: /^Fire/ }).getAttribute("aria-disabled")).toBeNull();
    // The read fails: the row stays blocked and says the use is unknown.
    await act(async () => refuseStacks(new Error("The lights service did not answer.")));
    expect(html.getAttribute("aria-disabled")).toBe("true");
    expect(within(html).getByText("HTML use unknown")).toBeTruthy();
  });

  it("the hint follows the stacks answer while the row is pointed at", async () => {
    patchSnap({ scenes: stacked() });
    api.scenes.list.mockResolvedValue(stacked());
    let answer: (value: unknown) => void = () => {};
    api.stacks.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    render(<Harness groupId="g-one" />);
    const html = await screen.findByRole("button", { name: /Sample/ });
    fireEvent.pointerEnter(html);
    const hint = () => document.querySelector("[data-testid='effect-picker'] > p:last-of-type")?.textContent ?? "";
    expect(hint()).toBe("Checking HTML use");
    // The stack the other group plays uses no HTML: the row opens, and the hint no longer says
    // the use is being checked while the pointer is still on the row.
    await act(async () =>
      answer({ stacks: [{ id: "stack:Twice", name: "Twice", layers: 2, html_layers: 0, missing: [] }] }),
    );
    expect(html.getAttribute("aria-disabled")).toBeNull();
    expect(hint()).not.toContain("Checking HTML use");
  });

  it("a group already playing HTML may swap it in an over-limit scene: the count stays the same", async () => {
    // Three HTML groups, which is one over the limit. This group's own HTML is the slot it swaps,
    // so its count does not change: the picker leaves its rows open, and the daemon's refusal on
    // save (if the scene is still over the limit) is what the owner sees.
    const over = answer(2);
    over.scenes[0]!.groups[0]!.plays = { type: "effect", effect: "html:sample", props: {} };
    patchSnap({ scenes: over });
    api.scenes.list.mockResolvedValue(over);
    render(<Harness groupId="g-one" />);
    const html = await screen.findByRole("button", { name: /Sample/ });
    expect(html.getAttribute("aria-disabled")).toBeNull();
    expect(within(html).queryByText(/HTML already/)).toBeNull();
  });

  // Plan Task 11: patterns are in the picker with the effects, under a heading of their own, and
  // each says what it was built on and how it would land on this group.
  it("a Patterns heading lists the patterns with their kind", async () => {
    serveFans();
    render(<Harness groupId="g-fans" />);
    const heading = await screen.findByRole("heading", { name: "Patterns" });
    // After Stacks, as the plan says.
    expect(screen.getAllByRole("heading").map((h) => h.textContent)).toEqual([
      "Off",
      "Built-in",
      "Your effects",
      "Patterns",
    ]);
    const section = heading.closest("section") as HTMLElement;
    const rows = within(section).getAllByRole("button").map((b) => b.textContent ?? "");
    expect(rows.some((r) => r.includes("Front fans") && r.includes("ring of 40"))).toBe(true);
    expect(rows.some((r) => r.includes("Intake") && r.includes("ring of 12"))).toBe(true);
  });

  it("a pattern that fits every device is marked Fits", async () => {
    serveFans();
    render(<Harness groupId="g-fans" />);
    const fits = await screen.findByRole("button", { name: /Front fans/ });
    expect(within(fits).getByText("Fits")).toBeTruthy();
    // The one that would not fit carries the count instead, and no Fits mark.
    const stretches = screen.getByRole("button", { name: /Intake/ });
    expect(within(stretches).queryByText("Fits")).toBeNull();
  });

  it("a pattern that would stretch two devices says so and can still be chosen", async () => {
    serveFans();
    render(<Harness groupId="g-fans" />);
    const intake = await screen.findByRole("button", { name: /Intake/ });
    expect(within(intake).getByText("2 devices would be stretched")).toBeTruthy();
    // Nothing is refused: it is chosen like any effect.
    fireEvent.click(intake);
    await waitFor(() => expect(lastPlays("g-fans")).toEqual({ type: "effect", effect: "pattern:Intake" }));
  });

  it("choosing an effect before its detail loaded names it from the list and keeps its starting values", async () => {
    let release: (detail: EffectDetail) => void = () => undefined;
    const pending = new Promise<EffectDetail>((resolve) => {
      release = resolve;
    });
    api.effect.mockImplementationOnce(() => pending);
    render(<Harness />);
    // Clicked straight away, with no hover to fetch the detail first.
    fireEvent.click(await screen.findByRole("button", { name: /^Fire/ }));
    await waitFor(() => expect(api.effect).toHaveBeenCalled());
    await act(async () => {
      release(clone(DETAIL));
      await Promise.resolve();
    });
    await waitFor(() => expect(latest?.undoLabel).toBe("Play Fire"));
    const body = api.scenes.put.mock.calls.at(-1)?.[1] as { scene: Scene } | undefined;
    expect(body?.scene.groups[0]?.plays).toEqual({
      type: "effect",
      effect: "fire",
      props: { heat: { type: "number", value: 5 } },
    });
  });

  it("picking the effect already playing keeps its tuned settings and adds no undo step (#931 A-220)", async () => {
    const tuned = { speed: { type: "number" as const, value: 9 } };
    const saved = answer();
    saved.scenes[0]!.groups[0]!.plays = { type: "effect", effect: "aurora", props: clone(tuned) };
    patchSnap({ scenes: saved });
    api.scenes.list.mockResolvedValue(clone(saved));
    api.effect.mockImplementation(async (id: string) => ({
      ...clone(DETAIL),
      schema: { ...clone(DETAIL.schema), id, name: id },
      props: { speed: { type: "number", value: 1 } },
    }));
    render(<Harness />);
    const aurora = await screen.findByRole("button", { name: /Aurora/ });
    expect(aurora.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(aurora);
    await act(async () => Promise.resolve());
    // Nothing changed: the tuned settings are still the group's plays, no write carried the
    // detail's starting values over them, and there is no undo step for a non-change.
    expect(latest?.scene?.groups[0]?.plays).toEqual({ type: "effect", effect: "aurora", props: tuned });
    for (const call of api.scenes.put.mock.calls) {
      const body = call[1] as { scene: Scene };
      expect(body.scene.groups[0]!.plays).not.toEqual({
        type: "effect",
        effect: "aurora",
        props: { speed: { type: "number", value: 1 } },
      });
    }
    expect(latest?.canUndo).toBe(false);
  });

  it("hovering another row and back restores the tuned settings when the playing row is picked", async () => {
    const tuned = { speed: { type: "number" as const, value: 9 } };
    const saved = answer();
    saved.scenes[0]!.groups[0]!.plays = { type: "effect", effect: "aurora", props: clone(tuned) };
    patchSnap({ scenes: saved });
    api.scenes.list.mockResolvedValue(clone(saved));
    api.effect.mockImplementation(async (id: string) => ({
      ...clone(DETAIL),
      schema: { ...clone(DETAIL.schema), id, name: id },
      props: { speed: { type: "number", value: 1 } },
    }));
    render(<Harness />);
    const aurora = await screen.findByRole("button", { name: /Aurora/ });
    fireEvent.pointerEnter(screen.getByRole("button", { name: /^Fire/ }));
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
    fireEvent.pointerEnter(aurora);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "aurora" }));
    fireEvent.click(aurora);
    await waitFor(() => expect(api.scenes.put).toHaveBeenCalled());
    const body = api.scenes.put.mock.calls.at(-1)?.[1] as { scene: Scene };
    expect(body.scene.groups[0]!.plays).toEqual({ type: "effect", effect: "aurora", props: tuned });
    expect(latest?.canUndo).toBe(false);
  });

  it("hiding the window while pointing at an effect puts the group's own effect back (#931 A-221)", async () => {
    render(<Harness />);
    const fire = await screen.findByRole("button", { name: /Fire/ });
    fireEvent.pointerEnter(fire);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
    // Closing or hiding to the tray destroys the window with no unmount; the shell sends pagehide
    // for the page's last calls.
    fireEvent(window, new Event("pagehide"));
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "aurora" }));
  });

  it("hiding the page while pointing at an effect puts the group's own effect back (#931 A-221)", async () => {
    render(<Harness />);
    const fire = await screen.findByRole("button", { name: /Fire/ });
    fireEvent.pointerEnter(fire);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
    // Hidden to the tray without being destroyed: the page becomes hidden, with no unmount.
    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    fireEvent(document, new Event("visibilitychange"));
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "aurora" }));
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
  });

  it("a chosen effect survives pagehide", async () => {
    render(<Harness />);
    const fire = await screen.findByRole("button", { name: /Fire/ });
    fireEvent.click(fire);
    await waitFor(() => expect(lastPlays()).toEqual({ type: "effect", effect: "fire" }));
    fireEvent(window, new Event("pagehide"));
    await act(async () => Promise.resolve());
    expect(lastPlays()).toEqual({ type: "effect", effect: "fire" });
  });

  it("reopening the picker previews the effect's current starting values, not the last visit's (#919 A-222)", async () => {
    const withHeat = (heat: number): EffectDetail => ({
      ...clone(DETAIL),
      props: { heat: { type: "number", value: heat } },
    });
    const lastFireHeat = () => {
      for (const call of [...api.scenes.put.mock.calls].reverse()) {
        const body = call[1] as { scene: Scene };
        const plays = body.scene.groups[0]!.plays;
        if (plays.type === "effect" && plays.effect === "fire") {
          return plays.props.heat?.type === "number" ? plays.props.heat.value : null;
        }
      }
      return null;
    };
    api.effect.mockResolvedValue(withHeat(5));
    const first = render(<Harness />);
    fireEvent.pointerEnter(await screen.findByRole("button", { name: /Fire/ }));
    await waitFor(() => expect(lastFireHeat()).toBe(5));
    first.unmount();

    // The effect's starting values change while the picker is away (the Effects page, or
    // another window): the next visit asks again instead of previewing the remembered ones.
    api.effect.mockResolvedValue(withHeat(9));
    render(<Harness />);
    fireEvent.pointerEnter(await screen.findByRole("button", { name: /Fire/ }));
    await waitFor(() => expect(lastFireHeat()).toBe(9));
  });
});

/** Shows one effect detail's starting heat, as the group sheet reads it. */
function HeatProbe({ id }: { id: string }) {
  const detail = useEffectDetail(id);
  const heat = detail?.props.heat;
  return <div>{heat?.type === "number" ? heat.value : "none"}</div>;
}

describe("an effect detail read again (#919 A-222)", () => {
  const withHeat = (heat: number): EffectDetail => ({
    ...clone(DETAIL),
    props: { heat: { type: "number", value: heat } },
  });

  it("a fresh effectDetail call asks the daemon again instead of answering from the session memory", async () => {
    api.effect.mockResolvedValue(withHeat(5));
    expect((await effectDetail("direct-fire"))?.props.heat).toEqual({ type: "number", value: 5 });
    api.effect.mockResolvedValue(withHeat(9));
    expect((await effectDetail("direct-fire"))?.props.heat).toEqual({ type: "number", value: 9 });
    expect(api.effect).toHaveBeenCalledTimes(2);
  });

  it("the sheet's detail hook refetches when it opens again after the effect changed", async () => {
    api.effect.mockResolvedValue(withHeat(5));
    const first = render(<HeatProbe id="hook-fire" />);
    await screen.findByText("5");
    first.unmount();
    api.effect.mockResolvedValue(withHeat(9));
    render(<HeatProbe id="hook-fire" />);
    await screen.findByText("9");
  });
});
