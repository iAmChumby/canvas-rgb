import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshFans } from "@/lib/store";
import type { FanMode } from "@/proto/FanMode";
import type { FansStatus } from "@/proto/FansStatus";
import { FansView } from "@/views/FansView";
import { StripSlotsProvider } from "@/shell/PageHeader";

// Issue #295: the header editor keeps its own draft (mode, points, duty) while a write is out and
// while polls answer with the old mode. Before the fix the editor was keyed on the polled mode and
// drew the polled mode, so a poll that landed before the service's answer threw the choice away.
// The service here is a stub: `service` is what GET /fans answers, and a PATCH lands in it only
// when the test lets it.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get(this: HTMLElement) {
      return this.classList.contains("content") ? 1100 : 0;
    },
  });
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

/** Writes a test left waiting: the write queue is module-wide, so a stuck one would block the next test. */
const leftWaiting: (() => void)[] = [];

afterEach(async () => {
  await act(async () => {
    leftWaiting.splice(0).forEach((done) => done());
  });
  vi.restoreAllMocks();
  cleanup();
  window.history.replaceState({}, "", "/fans/");
  patchSnap({ fans: null, fansError: null });
});

const CURVE: FanMode = {
  mode: "curve",
  source: { type: "cpu" },
  points: [
    { temp_c: 30, percent: 30 },
    { temp_c: 50, percent: 45 },
    { temp_c: 70, percent: 70 },
    { temp_c: 85, percent: 100 },
  ],
};

/** What the service answers: the demo's status with the modes the test says. */
let service: { modes: Record<string, FanMode>; profile: string };
let base: FansStatus;

function answer(): FansStatus {
  return {
    ...base,
    active_profile: service.profile,
    headers: base.headers.map((h) => {
      const mode = service.modes[h.id] ?? { mode: "bios" as const };
      return { ...h, mode, on_bios: mode.mode === "bios" };
    }),
  };
}

/** A PATCH that waits for the test: `land()` makes the service take the mode and answers the call. */
function slowPatch() {
  const waiting: { header: string; mode: FanMode; done: () => void }[] = [];
  const spy = vi.spyOn(api, "patchFanHeader").mockImplementation(
    (header: string, mode: FanMode) =>
      new Promise((resolve) => {
        waiting.push({
          header,
          mode,
          done: () => {
            service.modes[header] = mode;
            resolve({} as never);
          },
        });
      }),
  );
  leftWaiting.push(() => waiting.splice(0).forEach((w) => w.done()));
  return { spy, waiting, land: () => waiting.splice(0).forEach((w) => w.done()) };
}

async function poll(times = 1) {
  for (let i = 0; i < times; i++) {
    await act(async () => {
      await refreshFans();
    });
  }
}

/** The fans page on the CPU fan (the first header), the service answering `service`. */
async function page(modes: Record<string, FanMode> = {}, profile = "Default", floorPercent?: number) {
  window.history.replaceState({}, "", "/fans/");
  base = await api.fans();
  if (floorPercent !== undefined) base = { ...base, floor_percent: floorPercent };
  service = { modes, profile };
  vi.spyOn(api, "fans").mockImplementation(async () => answer());
  await poll();
  render(
    <StripSlotsProvider>
      <main className="content">
        <FansView />
      </main>
    </StripSlotsProvider>,
  );
  await screen.findByRole("radiogroup", { name: "CPU fan mode" });
}

const radio = (name: string) => screen.getByRole("radio", { name });
const checked = (name: string) => radio(name).getAttribute("aria-checked") === "true";
/**
 * What a number entry holds. Out of focus the entry counts toward its value over time (a tween the
 * test clock never runs), so focus it: a focused entry shows the value exactly.
 */
const field = (label: string) => {
  const input = screen.getByLabelText(label) as HTMLInputElement;
  fireEvent.focus(input);
  return input;
};

async function typeInto(label: string, value: string) {
  const input = await screen.findByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

describe("the header editor keeps its draft (#295)", () => {
  it("stays on Curve with the edited point while polls answer the old mode", async () => {
    await page();
    // The service accepts every write but keeps answering BIOS (a stale answer).
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    fireEvent.click(radio("Curve"));
    await waitFor(() => expect(checked("Curve")).toBe(true));
    await waitFor(() => expect(document.querySelectorAll(".curve-row").length).toBeGreaterThan(0));
    await typeInto("Point 1 percent", "60");
    await waitFor(() => expect(sent.some((m) => m.mode === "curve" && m.points[0]?.percent === 60)).toBe(true));
    await poll(4);
    expect(checked("Curve")).toBe(true);
    expect(field("Point 1 percent").value).toBe("60");
  });

  it("a mode write that is slower than a poll is not flipped back", async () => {
    await page();
    const patch = slowPatch();
    fireEvent.click(radio("Curve"));
    await waitFor(() => expect(patch.spy).toHaveBeenCalledTimes(1));
    // Three polls land while the write is out; the service still says BIOS.
    await poll(3);
    expect(checked("Curve")).toBe(true);
    expect(checked("BIOS")).toBe(false);
    expect(document.querySelectorAll(".curve-row").length).toBeGreaterThan(0);
    expect(patch.spy).toHaveBeenCalledTimes(1);
    // The write lands, the service answers Curve, and the editor is still on it.
    await act(async () => {
      patch.land();
    });
    await poll(2);
    expect(checked("Curve")).toBe(true);
    expect(document.querySelectorAll(".curve-row").length).toBeGreaterThan(0);
  });

  it("points typed while a Curve write is out survive that write landing", async () => {
    await page({ cpu_fan: CURVE });
    const patch = slowPatch();
    await typeInto("Point 1 percent", "60");
    await waitFor(() => expect(patch.spy).toHaveBeenCalledTimes(1));
    await typeInto("Point 2 percent", "65");
    await act(async () => {
      patch.land();
    });
    await waitFor(() => expect(patch.spy).toHaveBeenCalledTimes(2));
    await poll(2);
    expect(field("Point 1 percent").value).toBe("60");
    expect(field("Point 2 percent").value).toBe("65");
    await act(async () => {
      patch.land();
    });
    await poll(2);
    expect(checked("Curve")).toBe(true);
    expect(field("Point 2 percent").value).toBe("65");
  });

  it("selecting another header loads that header's own mode", async () => {
    await page({ cpu_fan: CURVE, sys_fan1: { mode: "fixed", percent: 55 } });
    expect(checked("Curve")).toBe(true);
    fireEvent.click(screen.getByText("System fan 1"));
    await screen.findByRole("radiogroup", { name: "System fan 1 mode" });
    expect(checked("Fixed %")).toBe(true);
    expect(field("System fan 1 duty value").value).toBe("55");
  });

  it("switching the profile loads the new profile's mode for the header", async () => {
    await page({ cpu_fan: CURVE });
    expect(checked("Curve")).toBe(true);
    service = { modes: { cpu_fan: { mode: "fixed", percent: 40 } }, profile: "Quiet" };
    await poll();
    await waitFor(() => expect(checked("Fixed %")).toBe(true));
    expect(field("CPU fan duty value").value).toBe("40");
  });

  it("a mode another client set, once no write is pending, is shown", async () => {
    await page({ cpu_fan: CURVE });
    service.modes.cpu_fan = { mode: "fixed", percent: 45 };
    await poll();
    await waitFor(() => expect(checked("Fixed %")).toBe(true));
    expect(field("CPU fan duty value").value).toBe("45");
  });

  it("another client setting back the mode this editor sent is shown", async () => {
    await page();
    const patch = slowPatch();
    fireEvent.click(radio("Fixed %"));
    await waitFor(() => expect(patch.spy).toHaveBeenCalledTimes(1));
    const first = patch.waiting[0];
    if (!first) throw new Error("the editor sent no mode");
    const sentMode = first.mode as FanMode & { percent: number };
    await act(async () => {
      patch.land();
    });
    // The poll confirms this editor's own write; the "sent" mark must not outlive that.
    await poll(2);
    expect(checked("Fixed %")).toBe(true);
    // Another client moves the header to Curve, then puts the mode this editor sent back.
    service.modes.cpu_fan = CURVE;
    await poll();
    await waitFor(() => expect(checked("Curve")).toBe(true));
    service.modes.cpu_fan = sentMode;
    await poll();
    await waitFor(() => expect(checked("Fixed %")).toBe(true));
    expect(field("CPU fan duty value").value).toBe(String(sentMode.percent));
  });

  it("the last curve edit before another header is picked is still sent", async () => {
    await page({ cpu_fan: CURVE });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    await typeInto("Point 1 percent", "60");
    // That edit waits 250 ms; picking another header closes this editor before the timer fires.
    fireEvent.click(screen.getByText("System fan 1"));
    await screen.findByRole("radiogroup", { name: "System fan 1 mode" });
    await waitFor(() => expect(sent.some((m) => m.mode === "curve" && m.points[0]?.percent === 60)).toBe(true));
  });

  it("a curve edit waiting when the profile switches is not written into the new profile", async () => {
    await page({ cpu_fan: CURVE });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    await typeInto("Point 1 percent", "60");
    // Before the 250 ms timer fires, the profile changes (another client, or the profile keys):
    // the editor closes, and the service would write a curve sent now into the new profile.
    service.profile = "Quiet";
    await poll();
    await screen.findByRole("radiogroup", { name: "CPU fan mode" });
    // Closing cleared the timer; the only send left would be the close's own flush, which ran.
    expect(sent.some((m) => m.mode === "curve" && m.points[0]?.percent === 60)).toBe(false);
  });

  it("a refused write puts the editor back on the service's mode and says why", async () => {
    await page({ cpu_fan: CURVE });
    vi.spyOn(api, "patchFanHeader").mockRejectedValue(new ApiFailure(422, "validation", "refused for the test"));
    fireEvent.click(radio("BIOS"));
    await screen.findByText("refused for the test");
    await waitFor(() => expect(checked("Curve")).toBe(true));
  });

  // Issue #912 (F2): a point on the same temperature is neither neighbour, so a duplicate can
  // be typed away; still, no typed edit moves a point past a strict neighbour.
  it("a duplicate temperature can be typed away, and typing stops before the next point", async () => {
    const dup: FanMode = {
      mode: "curve",
      source: { type: "cpu" },
      points: [
        { temp_c: 40, percent: 40 },
        { temp_c: 40, percent: 60 },
        { temp_c: 41, percent: 100 },
      ],
    };
    await page({ cpu_fan: dup });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    // Typing past the strict neighbour at 41 stops at 40, and onto the duplicate is allowed.
    await typeInto("Point 1 temperature", "45");
    await waitFor(() => expect(sent.length).toBeGreaterThan(0));
    const stopped = sent.at(-1);
    expect(stopped?.mode).toBe("curve");
    if (stopped?.mode === "curve") {
      expect(Math.max(...stopped.points.map((p) => p.temp_c))).toBeLessThanOrEqual(41);
      expect(stopped.points.some((p) => p.temp_c === 45)).toBe(false);
    }
    // Typing away from the duplicate: 39 is taken, not collapsed back onto 40.
    const before = sent.length;
    await typeInto("Point 1 temperature", "39");
    await waitFor(() => expect(sent.length).toBeGreaterThan(before));
    const moved = sent.at(-1);
    if (moved?.mode === "curve") {
      expect(moved.points.map((p) => p.temp_c)).toContain(39);
    } else {
      throw new Error("expected a curve mode");
    }
    expect(field("Point 1 temperature").value).toBe("39");
  });

  // Issue #912 (F3): a status reporting a floor above 100 reads as 100 on the page, and the
  // Curve and Add point writes send 100, never 120.
  it("a reported floor of 120 reads as 100 and sends 100", async () => {
    await page({}, "Default", 120);
    await waitFor(() => expect(document.body.textContent).toContain("lowest speed 100%"), { timeout: 3000 });
    expect(document.body.textContent).not.toContain("120%");
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    fireEvent.click(radio("Curve"));
    await waitFor(() => expect(sent.some((m) => m.mode === "curve")).toBe(true));
    const curveSent = sent.find((m) => m.mode === "curve");
    if (curveSent?.mode === "curve") {
      expect(curveSent.points.every((p) => p.percent <= 100)).toBe(true);
      expect(Math.max(...curveSent.points.map((p) => p.percent))).toBe(100);
    }
    fireEvent.click(screen.getByRole("button", { name: "Add point" }));
    await waitFor(() => expect(sent.length).toBeGreaterThan(1));
    const added = sent.at(-1);
    if (added?.mode === "curve") {
      expect(added.points.every((p) => p.percent <= 100)).toBe(true);
      expect(added.points.some((p) => p.percent === 100)).toBe(true);
    } else {
      throw new Error("expected a curve mode");
    }
  });
});
