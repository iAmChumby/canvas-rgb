// #1211: a preset on the Effects page changes only the groups that already play the effect.
// The preset keys used to send no groups, which the daemon reads as every group, so a scene
// with a different effect in each group lost the others. With none playing the effect the page
// says so instead of touching any group.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { getSnap, patchSnap, refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import type { Group } from "@/proto/Group";
import type { Scene } from "@/proto/Scene";
import type { ScenesResponse } from "@/proto/ScenesResponse";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  // The demo backend reads its scenario once, on its first answer: every test uses this URL.
  window.history.replaceState({}, "", "/effects/?state=presets");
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

function group(id: string, name: string, plays?: string): Group {
  return {
    id,
    name,
    members: ["openrgb:strip-1#z0"],
    plays: plays ? { type: "effect", effect: plays, props: {} } : { type: "off" },
    mode: "flow_across",
    brightness: 100,
  };
}

function scenesWith(groups: Group[]): ScenesResponse {
  const scene: Scene = { id: "s", name: "Scene", rev: 1, groups };
  return { active: "s", scenes: [scene], group_states: groups.map((g) => ({ id: g.id, failed: null, fits: [] })) };
}

function gaming() {
  const scenes = getSnap().scenes;
  return scenes?.scenes.find((s) => s.id === "gaming") ?? null;
}

describe("a preset on the Effects page (#1211)", () => {
  it("changes only the groups that play the effect on the fake daemon", async () => {
    await act(async () => {
      await refreshAll();
    });
    const before = gaming();
    expect(before).not.toBeNull();
    const untouched = ["g-ram", "g-gpu", "g-desk"].map((id) => ({
      id,
      plays: before!.groups.find((g) => g.id === id)?.plays,
    }));
    expect(untouched.map((u) => u.plays)).not.toContainEqual({ type: "off" });

    render(
      <>
        <NotifyHost />
        <EffectsView />
      </>,
    );
    await screen.findByRole("heading", { name: "Aurora" });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Apply preset Late shift" }));
    });

    // Case fans changed to Late shift.
    await waitFor(() => {
      const scene = gaming();
      const caseFans = scene?.groups.find((g) => g.id === "g-case");
      expect(caseFans?.plays.type).toBe("effect");
      if (caseFans?.plays.type === "effect") {
        expect(caseFans.plays.effect).toBe("aurora");
        expect(caseFans.plays.props.speed).toEqual({ type: "number", value: 35 });
      }
    });
    // The other groups were left on their own effects.
    const after = gaming();
    expect(after).not.toBeNull();
    for (const { id, plays } of untouched) {
      expect(after!.groups.find((g) => g.id === id)?.plays).toEqual(plays);
    }
  });

  it("sends the groups that play the effect", async () => {
    await act(async () => {
      await refreshAll();
    });
    patchSnap({
      status: {
        ...getSnap().status!,
        active_scene: { id: "s", name: "Scene" },
        active_effects: ["aurora"],
      },
      scenes: scenesWith([
        group("g-case", "Case fans", "aurora"),
        group("g-ram", "Memory", "rainbow_wave"),
        // The same name twice: a name would find only the first of the two.
        group("g-case-2", "Case fans", "rainbow_wave"),
      ]),
    });
    render(
      <>
        <NotifyHost />
        <EffectsView />
      </>,
    );
    await screen.findByRole("heading", { name: "Aurora" });
    const activate = vi.spyOn(api, "activateEffect").mockResolvedValue({ ok: true });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Apply preset Late shift" }));
    });

    await waitFor(() =>
      expect(activate).toHaveBeenCalledWith("aurora", {
        props: {},
        preset: "Late shift",
        groups: ["g-case"],
      }),
    );
  });

  it("says so and touches no group when none plays the effect", async () => {
    await act(async () => {
      await refreshAll();
    });
    patchSnap({
      status: {
        ...getSnap().status!,
        active_scene: { id: "s", name: "Scene" },
        active_effects: ["solid"],
      },
      scenes: scenesWith([group("g-ram", "Memory", "solid")]),
    });
    render(
      <>
        <NotifyHost />
        <EffectsView />
      </>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "Aurora" }));
    await screen.findByRole("heading", { name: "Aurora" });
    await screen.findByRole("button", { name: "Apply preset Late shift" });
    const activate = vi.spyOn(api, "activateEffect").mockResolvedValue({ ok: true });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Apply preset Late shift" }));
    });

    expect(await screen.findByText(/Not applied: No group plays this effect\./)).toBeTruthy();
    expect(activate).not.toHaveBeenCalled();
    expect(getSnap().scenes?.scenes[0]?.groups[0]?.plays).toEqual({ type: "effect", effect: "solid", props: {} });
  });
});
