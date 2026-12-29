import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { effectMissing, effectNameOf, missingEffectWords, playing, readableEffectId } from "@/lib/status";
import { patchSnap } from "@/lib/store";
import { Rail } from "@/shell/Rail";
import { StatusStrip } from "@/shell/StatusStrip";
import { StripSlotsProvider } from "@/shell/PageHeader";
import { DEMO_SCENES } from "@/lib/fixtures";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { Status } from "@/proto/Status";

// With scenes every group plays its own effect, so the places that used to name "the" effect name
// the scene: the strip, the rail deck, the rail's Effects row. And a missing effect is never shown
// as its raw id.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children, prefetch, ...rest }: React.ComponentProps<"a"> & { prefetch?: boolean }) => {
    void prefetch;
    return (
      <a href={href} {...rest}>
        {children}
      </a>
    );
  },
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
});

afterEach(() => {
  cleanup();
});

const effect = (id: string, name: string): EffectSummary => ({ id, name }) as unknown as EffectSummary;
const EFFECTS = [effect("aurora", "Aurora"), effect("rainbow_wave", "Rainbow Wave")];

const status = (over: Partial<Status> = {}): Status => ({
  version: "0.14.0",
  power: "running",
  brightness: 100,
  fps_target: 30,
  fps_measured: 30,
  frame_time_ms: 33.3,
  frames_rendered: 0,
  parked: false,
  devices_connected: 12,
  devices_total: 12,
  preview_subscribers: 0,
  active_effects: ["aurora", "rainbow_wave"],
  active_scene: { id: "gaming", name: "Gaming" },
  openrgb: "connected",
  service: "connected",
  service_down_ms: null,
  conflicts: [],
  show_zone_panel: false,
  onboarding_complete: true,
  faults: [],
  ...over,
});

describe("an effect's name for a reader", () => {
  it("reads the effects list, and never the raw id", () => {
    expect(effectNameOf(EFFECTS, "aurora")).toBe("Aurora");
    expect(effectNameOf(EFFECTS, "html:glow-removed")).toBe("Missing effect");
    expect(effectMissing(EFFECTS, "html:glow-removed")).toBe(true);
    expect(effectMissing(EFFECTS, "aurora")).toBe(false);
  });

  it("gives a readable form while the list has not arrived, and is not 'missing' then", () => {
    expect(effectNameOf(null, "html:glow-removed")).toBe("Glow Removed");
    expect(effectMissing(null, "html:glow-removed")).toBe(false);
    expect(readableEffectId("html:glow-remo")).toBe("Glow Remo");
    expect(readableEffectId("rainbow_wave")).toBe("Rainbow Wave");
    expect(readableEffectId("html:")).toBe("Missing effect");
  });

  it("shows a missing effect's name when known, else plain words, never the raw id", () => {
    const known = [{ id: "html:ink-drop", name: "Ink Drop" }] as unknown as EffectSummary[];
    expect(missingEffectWords("no effect with the id html:ink-drop", known)).toBe("Ink Drop is no longer installed.");
    expect(missingEffectWords("no effect with the id html:ink-drop", [])).toBe("This effect is no longer installed.");
    expect(missingEffectWords("no effect with the id html:My Effect", [])).toBe("This effect is no longer installed.");
    expect(missingEffectWords("no pattern with the id pattern:ring", known)).toBe("This pattern no longer exists.");
    expect(missingEffectWords("the effect could not start", known)).toBe("the effect could not start");
    expect(missingEffectWords(null, known)).toBeNull();
  });
});

describe("what is playing", () => {
  it("is the scene's name, with how many devices are lit", () => {
    expect(playing(status(), EFFECTS)).toEqual({ name: "Gaming", detail: "on 12 devices", count: true });
  });

  it("is the scene's name even when every group is off", () => {
    expect(playing(status({ active_effects: [] }), EFFECTS)).toMatchObject({ name: "Gaming", detail: "all off" });
  });

  it("says 'No scene yet' when there is no scene", () => {
    const none = playing(status({ active_scene: null, active_effects: [] }), EFFECTS);
    expect(none.name).toBe("No scene yet");
    expect(none.name).not.toMatch(/layout/i);
  });
});

describe("the rail with a scene", () => {
  const mountRail = () =>
    render(
      <StripSlotsProvider>
        <Rail pathname="/" />
      </StripSlotsProvider>,
    );

  it("titles the deck with the scene's name and its group count, not an effect", () => {
    patchSnap({
      status: status(),
      effects: EFFECTS,
      scenes: { active: "gaming", scenes: structuredClone(DEMO_SCENES.scenes), group_states: [] },
    });
    mountRail();
    const deck = screen.getByRole("region", { name: "The deck" });
    const row = deck.querySelector(".rail-deck-row") as HTMLElement;
    expect(row.textContent).toContain("Gaming");
    expect(row.textContent).toContain("4 groups");
    expect(row.textContent).not.toContain("Aurora");
  });

  it("describes a value the icon rail does not draw, and names the page in its tooltip (#882)", () => {
    const narrow = document.createElement("style");
    narrow.textContent = ".rail-value { display: none; }";
    document.head.append(narrow);
    patchSnap({
      status: status(),
      effects: EFFECTS,
      scenes: { active: "gaming", scenes: structuredClone(DEMO_SCENES.scenes), group_states: [] },
    });
    mountRail();
    const value = document.querySelector<HTMLElement>(".rail-link .rail-value")!;
    const link = value.closest<HTMLElement>(".rail-link")!;
    expect(link.getAttribute("aria-description")).toBe(value.textContent);
    expect(value.dataset.tip).toBe(`${link.dataset.label} ${value.textContent}`);
    narrow.remove();
  });

  it("does not show the playing effect on the Effects row", () => {
    patchSnap({ status: status(), effects: EFFECTS });
    mountRail();
    const link = screen.getByRole("link", { name: /Effects/ });
    expect(within(link).queryByText("Aurora")).toBeNull();
  });
});

describe("the status strip", () => {
  it("names the scene, and says offline in words when the daemon is away", () => {
    patchSnap({ status: status(), effects: EFFECTS, statusError: null });
    const { unmount } = render(
      <StripSlotsProvider>
        <StatusStrip detailsOpen={false} onDetailsOpen={() => {}} />
      </StripSlotsProvider>,
    );
    expect(document.querySelector(".strip-effect-name")?.textContent).toBe("Gaming");
    unmount();
    patchSnap({ status: null, statusError: "refused" });
    render(
      <StripSlotsProvider>
        <StatusStrip detailsOpen={false} onDetailsOpen={() => {}} />
      </StripSlotsProvider>,
    );
    expect(document.querySelector(".strip-effect-name")?.textContent).toBe("Offline");
  });

  const strip = () =>
    render(
      <StripSlotsProvider>
        <StatusStrip detailsOpen={false} onDetailsOpen={() => {}} />
      </StripSlotsProvider>,
    );
  const mark = () => document.querySelector(".strip-mark") as HTMLElement;

  it("says a group is dark in words, never 'All connected' over it", () => {
    const states = DEMO_SCENES.scenes[0]?.groups.map((g, i) => ({ id: g.id, failed: i === 0 ? "gone" : null, fits: [] })) ?? [];
    patchSnap({
      status: status(),
      effects: EFFECTS,
      statusError: null,
      scenes: { active: "gaming", scenes: structuredClone(DEMO_SCENES.scenes), group_states: states },
      scenesError: null,
    });
    strip();
    expect(mark().getAttribute("aria-label")).toBe("1 group dark");
    expect(mark().textContent).toContain("1 group dark");
    expect(mark().textContent).not.toContain("All connected");
    expect(mark().getAttribute("data-tone")).toBe("warn");
  });

  it("does not count a script that keeps failing while the group still draws as dark", () => {
    const states =
      DEMO_SCENES.scenes[0]?.groups.map((g, i) => ({
        id: g.id,
        failed: i === 0 ? "script: Error: oops is not defined" : null,
        still_drawing: i === 0,
        fits: [],
      })) ?? [];
    patchSnap({
      status: status(),
      effects: EFFECTS,
      statusError: null,
      scenes: { active: "gaming", scenes: structuredClone(DEMO_SCENES.scenes), group_states: states },
      scenesError: null,
    });
    strip();
    expect(mark().getAttribute("aria-label")).not.toContain("group dark");
    expect(mark().textContent).not.toContain("group dark");
  });

  it("says the scenes could not be read, where the scene's name would otherwise sit over a green tick", () => {
    patchSnap({ status: status(), effects: EFFECTS, statusError: null, scenes: null, scenesError: "refused" });
    strip();
    expect(mark().getAttribute("aria-label")).toBe("Scenes not read");
    expect(mark().getAttribute("data-tone")).toBe("warn");
  });

  it("is all connected again once every group lights and the scenes are read", () => {
    patchSnap({
      status: status(),
      effects: EFFECTS,
      statusError: null,
      scenes: { active: "gaming", scenes: structuredClone(DEMO_SCENES.scenes), group_states: [] },
      scenesError: null,
    });
    strip();
    expect(mark().getAttribute("data-tone")).toBe("ok");
  });
});
