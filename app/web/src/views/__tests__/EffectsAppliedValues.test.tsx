// #741: the Properties panel names what it edits ("Starting values") and reads out, above the
// controls, what each group of the playing scene actually runs where it differs from them.
// The preview's caption says whether it is the live feed or a still.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { getSnap, patchSnap, refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { Group } from "@/proto/Group";
import type { Props } from "@/proto/props";
import type { PropValue } from "@/proto/PropValue";
import type { Scene } from "@/proto/Scene";
import type { ScenesResponse } from "@/proto/ScenesResponse";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/effects/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children }: { href: string; children?: React.ReactNode }) => <a href={href}>{children}</a>,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const URL = "/effects/?state=html,stack";

beforeAll(() => {
  // The demo backend reads its scenario once, on its first answer: every test uses this URL.
  window.history.replaceState({}, "", URL);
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

const n = (value: number): PropValue => ({ type: "number", value });

function group(id: string, name: string, plays?: { effect: string; props?: Props }): Group {
  return {
    id,
    name,
    members: ["openrgb:strip-1#z0"],
    plays: plays ? { type: "effect", effect: plays.effect, props: plays.props ?? {} } : { type: "off" },
    mode: "flow_across",
    brightness: 100,
  };
}

function scenesWith(groups: Group[]): ScenesResponse {
  const scene: Scene = { id: "s", name: "Scene", rev: 1, groups };
  return { active: "s", scenes: [scene], group_states: groups.map((g) => ({ id: g.id, failed: null, fits: [] })) };
}

async function mount() {
  await act(async () => {
    await refreshAll();
  });
  patchSnap({
    status: {
      ...getSnap().status!,
      active_scene: { id: "s", name: "Scene" },
      // Another effect is playing: the one under test is idle, so its action is Play.
      active_effects: ["white"],
    },
  });
  render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <StripSlot kind="actions" />
      <EffectsView />
    </StripSlotsProvider>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Aurora" }));
  await screen.findByRole("heading", { name: "Aurora" });
}

/** The readout block, found by the one scope line it shows. */
function readout(): HTMLElement {
  return screen.getByText("Playing scene").parentElement as HTMLElement;
}

describe("the Starting values panel", () => {
  it("names the panel for what it edits", async () => {
    await mount();
    expect(screen.getByRole("heading", { name: "Starting values" })).toBeTruthy();
  });

  it("reads out each playing group's own values where they differ from the starting values", async () => {
    await mount();
    patchSnap({
      scenes: scenesWith([
        group("g-case", "Case fans", { effect: "aurora", props: { speed: n(35), scale: n(4) } }),
        group("g-ram", "Memory", { effect: "rainbow_wave" }),
        group("g-gpu", "Graphics card"),
      ]),
    });
    await waitFor(() => expect(readout().textContent).toContain("Speed 35, Scale 4"));
    const box = readout();
    expect(within(box).getByText("Case fans")).toBeTruthy();
    // Only groups that play this effect get a line.
    expect(box.textContent).not.toContain("Memory");
    expect(box.textContent).not.toContain("Graphics card");
  });

  it("says a group matches the starting values when nothing differs", async () => {
    await mount();
    patchSnap({ scenes: scenesWith([group("g-case", "Case fans", { effect: "aurora", props: {} })]) });
    await waitFor(() => expect(readout().textContent).toContain("Case fans: same as the starting values"));
  });

  it("keeps its one line when no group in the playing scene plays the effect", async () => {
    await mount();
    patchSnap({ scenes: scenesWith([group("g-ram", "Memory", { effect: "rainbow_wave" })]) });
    await waitFor(() => expect(readout().textContent).toContain("No group plays this effect."));
  });

  it("moves a group's line as the starting values are edited", async () => {
    await mount();
    patchSnap({
      scenes: scenesWith([group("g-case", "Case fans", { effect: "aurora", props: { speed: n(35), scale: n(4) } })]),
    });
    await waitFor(() => expect(readout().textContent).toContain("Speed 35, Scale 4"));
    vi.spyOn(api, "patchEffectDefaults").mockResolvedValue({ ok: true });
    const speed = screen.getByLabelText("Speed value");
    fireEvent.focus(speed);
    fireEvent.change(speed, { target: { value: "35" } });
    fireEvent.blur(speed);
    // The edit now matches the group, so Speed drops out; Scale still differs.
    await waitFor(() => expect(readout().textContent).toContain("Scale 4"));
    expect(readout().textContent).not.toContain("Speed 35");
  });

  it("captions the preview live only while the feed follows this effect", async () => {
    await mount();
    patchSnap({ status: { ...getSnap().status!, active_effects: ["aurora"] } });
    expect(await screen.findByText("Live")).toBeTruthy();
    patchSnap({ status: { ...getSnap().status!, active_effects: ["white"] } });
    expect(await screen.findByText("Not live")).toBeTruthy();
  });
});
