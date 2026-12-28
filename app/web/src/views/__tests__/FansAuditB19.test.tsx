import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { api } from "@/lib/endpoints";
import { getSnap, patchSnap, refreshFans } from "@/lib/store";
import type { CurvePoint } from "@/proto/CurvePoint";
import type { FanMode } from "@/proto/FanMode";
import type { FansStatus } from "@/proto/FansStatus";
import { FanCurveEditor } from "@/views/FanCurveEditor";
import { FansView } from "@/views/FansView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// B19 (#724, #725, #731, #736, #737, #741, #747): Escape cancels a curve drag, the grab pads
// are 28 px, a removed point can be undone where it was removed, a stopped fan is said stopped,
// "Saved" stands beside the keys until the next change, and the panel words say the thing.

// The empty Temperatures panel's Help link asks the router to open Help. There is no router here.
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/fans/",
}));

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
  // jsdom has no pointer capture: the chart asks for it on a press, as a browser allows.
  Element.prototype.setPointerCapture = () => {};
  Element.prototype.releasePointerCapture = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
  window.history.replaceState({}, "", "/fans/");
  patchSnap({ fans: null, fansError: null });
});

const START: CurvePoint[] = [
  { temp_c: 30, percent: 30 },
  { temp_c: 50, percent: 45 },
  { temp_c: 70, percent: 70 },
];

describe("the curve chart's drag (#724, #725)", () => {
  it("Escape mid-drag puts the points back and the release commits nothing", () => {
    const onCommit = vi.fn();
    function Harness() {
      const [points, setPoints] = useState<CurvePoint[]>(START.map((p) => ({ ...p })));
      return (
        <FanCurveEditor
          header="cpu_fan"
          points={points}
          floor={20}
          currentTemp={null}
          currentDuty={null}
          onChange={setPoints}
          onCommit={onCommit}
        />
      );
    }
    const { container } = render(<Harness />);
    const pad = container.querySelector(".curve-point-pad") as SVGCircleElement;
    expect(pad.getAttribute("r")).toBe("14");
    fireEvent.pointerDown(pad, { clientX: 73, clientY: 85, pointerId: 1, pointerType: "mouse", button: 0 });
    fireEvent.pointerMove(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.pointerUp(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    expect(onCommit).not.toHaveBeenCalled();
    const first = container.querySelector(".curve-point") as SVGCircleElement;
    expect(first.getAttribute("aria-valuetext")).toBe("30 °C, 30%");
  });

  it("a window blur mid-drag puts the points back, and a later Escape does nothing", () => {
    const onCommit = vi.fn();
    function Harness() {
      const [points, setPoints] = useState<CurvePoint[]>(START.map((p) => ({ ...p })));
      return (
        <FanCurveEditor
          header="cpu_fan"
          points={points}
          floor={20}
          currentTemp={null}
          currentDuty={null}
          onChange={setPoints}
          onCommit={onCommit}
        />
      );
    }
    const { container } = render(<Harness />);
    const pad = container.querySelector(".curve-point-pad") as SVGCircleElement;
    fireEvent.pointerDown(pad, { clientX: 73, clientY: 85, pointerId: 1, pointerType: "mouse", button: 0 });
    fireEvent.pointerMove(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    fireEvent.blur(window);
    const first = container.querySelector(".curve-point") as SVGCircleElement;
    expect(first.getAttribute("aria-valuetext")).toBe("30 °C, 30%");
    // The drag is dead: Escape and the release commit nothing.
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.pointerUp(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    expect(onCommit).not.toHaveBeenCalled();
    expect(first.getAttribute("aria-valuetext")).toBe("30 °C, 30%");
  });

  it("a lost capture mid curve drag reverts like a cancel, and a lost capture after a release keeps the release", () => {
    const onCommit = vi.fn();
    function Harness() {
      const [points, setPoints] = useState<CurvePoint[]>(START.map((p) => ({ ...p })));
      return (
        <FanCurveEditor
          header="cpu_fan"
          points={points}
          floor={20}
          currentTemp={null}
          currentDuty={null}
          onChange={setPoints}
          onCommit={onCommit}
        />
      );
    }
    const { container } = render(<Harness />);
    const pad = container.querySelector(".curve-point-pad") as SVGCircleElement;
    fireEvent.pointerDown(pad, { clientX: 73, clientY: 85, pointerId: 1, pointerType: "mouse", button: 0 });
    fireEvent.pointerMove(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    fireEvent.lostPointerCapture(pad, { pointerId: 1, pointerType: "mouse" });
    expect(onCommit).not.toHaveBeenCalled();
    expect((container.querySelector(".curve-point") as SVGCircleElement).getAttribute("aria-valuetext")).toBe("30 °C, 30%");
    // A normal release still saves, and the browser's lost capture after it changes nothing.
    fireEvent.pointerDown(pad, { clientX: 73, clientY: 85, pointerId: 1, pointerType: "mouse", button: 0 });
    fireEvent.pointerMove(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    fireEvent.pointerUp(pad, { clientX: 120, clientY: 50, pointerId: 1, pointerType: "mouse" });
    expect(onCommit).toHaveBeenCalledTimes(1);
    fireEvent.lostPointerCapture(pad, { pointerId: 1, pointerType: "mouse" });
    expect(onCommit).toHaveBeenCalledTimes(1);
  });

  it("a lost capture mid hot-line drag reverts like a cancel", () => {
    const onHotCommit = vi.fn(async () => true);
    render(
      <FanCurveEditor
        header="CPU"
        points={START}
        floor={20}
        currentTemp={null}
        currentDuty={null}
        hot={{ kind: "cpu", limit_c: 74, user_set: false, auto_c: 74, rated_max_c: 89, ceiling_c: 84, max_settable_c: 82 }}
        onChange={vi.fn()}
        onCommit={vi.fn()}
        onHotCommit={onHotCommit}
      />,
    );
    const line = screen.getByRole("slider", { name: "Don't exceed temperature line" });
    fireEvent.pointerDown(line, { clientX: 180, clientY: 60, pointerId: 1, pointerType: "mouse", button: 0 });
    fireEvent.pointerMove(line, { clientX: 120, clientY: 60, pointerId: 1, pointerType: "mouse" });
    fireEvent.lostPointerCapture(line, { pointerId: 1, pointerType: "mouse" });
    expect(onHotCommit).not.toHaveBeenCalled();
    expect(line.getAttribute("aria-valuenow")).toBe("74");
  });

  it("arrow keys stop next to the neighbouring point, and duplicate temperatures do not break the chart (A-149)", () => {
    const onCommit = vi.fn();
    const { container } = render(
      <FanCurveEditor
        header="cpu_fan"
        points={[
          { temp_c: 30, percent: 30 },
          { temp_c: 35, percent: 50 },
        ]}
        floor={20}
        currentTemp={null}
        currentDuty={null}
        onChange={vi.fn()}
        onCommit={onCommit}
      />,
    );
    const first = container.querySelectorAll(".curve-point")[0] as SVGCircleElement;
    // Shift+ArrowRight is +5: it stops at 34, one degree before the neighbour at 35.
    fireEvent.keyDown(first, { key: "ArrowRight", shiftKey: true });
    expect(onCommit).toHaveBeenCalledWith([
      { temp_c: 34, percent: 30 },
      { temp_c: 35, percent: 50 },
    ]);

    // Two points already on the same temperature: the chart still renders and an arrow
    // key leaves the point where it is instead of pushing it past the top of the scale.
    cleanup();
    const onCommit2 = vi.fn();
    const again = render(
      <FanCurveEditor
        header="cpu_fan"
        points={[
          { temp_c: 100, percent: 50 },
          { temp_c: 100, percent: 90 },
        ]}
        floor={20}
        currentTemp={null}
        currentDuty={null}
        onChange={vi.fn()}
        onCommit={onCommit2}
      />,
    );
    const dup = again.container.querySelectorAll(".curve-point")[0] as SVGCircleElement;
    expect(dup.getAttribute("aria-valuetext")).toBe("100 °C, 50%");
    fireEvent.keyDown(dup, { key: "ArrowRight" });
    const sent = onCommit2.mock.calls.at(-1)?.[0] as Array<{ temp_c: number }> | undefined;
    expect(sent?.every((p) => p.temp_c <= 100)).toBe(true);
    // The duplicate on the same temperature is neither neighbour: ArrowLeft moves the point
    // away to 99 instead of leaving it pinned on the duplicate.
    fireEvent.keyDown(dup, { key: "ArrowLeft" });
    expect(onCommit2.mock.calls.at(-1)?.[0]).toEqual([
      { temp_c: 99, percent: 50 },
      { temp_c: 100, percent: 90 },
    ]);
  });

  it("the don't-exceed handle is 28 px wide, and Escape abandons its drag too", () => {
    const onHotCommit = vi.fn(async () => true);
    render(
      <FanCurveEditor
        header="CPU"
        points={START}
        floor={20}
        currentTemp={null}
        currentDuty={null}
        hot={{ kind: "cpu", limit_c: 74, user_set: false, auto_c: 74, rated_max_c: 89, ceiling_c: 84, max_settable_c: 82 }}
        onChange={vi.fn()}
        onCommit={vi.fn()}
        onHotCommit={onHotCommit}
      />,
    );
    const line = screen.getByRole("slider", { name: "Don't exceed temperature line" });
    expect(line.getAttribute("width")).toBe("28");
    fireEvent.pointerDown(line, { clientX: 180, clientY: 60, pointerId: 1, pointerType: "mouse", button: 0 });
    fireEvent.pointerMove(line, { clientX: 120, clientY: 60, pointerId: 1, pointerType: "mouse" });
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.pointerUp(line, { clientX: 120, clientY: 60, pointerId: 1, pointerType: "mouse" });
    expect(onHotCommit).not.toHaveBeenCalled();
    expect(line.getAttribute("aria-valuenow")).toBe("74");
  });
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

/** The fans page on the CPU fan, the service answering `service`. */
async function page(modes: Record<string, FanMode> = {}) {
  window.history.replaceState({}, "", "/fans/");
  base = await api.fans();
  service = { modes, profile: "Default" };
  vi.spyOn(api, "fans").mockImplementation(async () => answer());
  await act(async () => {
    await refreshFans();
  });
  render(
    <StripSlotsProvider>
      <header data-testid="strip">
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
      </header>
      <main className="content">
        <FansView />
      </main>
    </StripSlotsProvider>,
  );
  await screen.findByRole("radiogroup", { name: "CPU fan mode" });
}

describe("the fans page words and states (B19)", () => {
  it("says Select, lowest speed, and gives the empty Temperatures panel a cause and a route", async () => {
    await page({ cpu_fan: CURVE });
    expect(screen.getByText(/Select headers to set several at once\./)).toBeTruthy();
    expect(screen.queryByText(/Tick headers/)).toBeNull();
    expect(screen.getByTestId("strip").textContent).toContain("lowest speed");
    expect(document.querySelector(".fan-floor-note")?.textContent).toContain("Lowest speed 30%.");

    const fans = getSnap().fans!;
    act(() => {
      patchSnap({ fans: { ...fans, temps: [] } });
    });
    expect(await screen.findByText(/No temperatures are being read, so curves have nothing to follow\./)).toBeTruthy();
    const help = screen.getByRole("link", { name: "open Help" });
    expect(help.getAttribute("href")).toBe("/help");
  });

  it("a removed point can be put back where it was removed, through the same send", async () => {
    await page({ cpu_fan: CURVE });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    fireEvent.click(screen.getByRole("button", { name: "Remove point 2" }));
    const undo = await screen.findByRole("button", { name: "Undo remove point 2" });
    fireEvent.click(undo);
    await waitFor(() =>
      expect(
        sent.some((m) => m.mode === "curve" && m.points.length === 4 && m.points[1]?.temp_c === 50 && m.points[1]?.percent === 45),
      ).toBe(true),
    );
  });

  it("a typed temperature stops next to the neighbouring point, and Add point finds a free temperature (A-149)", async () => {
    await page({ cpu_fan: CURVE });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    // Typing the neighbour's exact temperature (50) stops one degree short of it.
    const input = screen.getByLabelText("Point 1 temperature");
    fireEvent.change(input, { target: { value: "50" } });
    fireEvent.blur(input);
    await waitFor(() =>
      expect(
        sent.some((m) => m.mode === "curve" && m.points[0]?.temp_c === 49),
      ).toBe(true),
    );
    expect(sent.some((m) => m.mode === "curve" && m.points.some((p, i) => i > 0 && p.temp_c === m.points[0]?.temp_c))).toBe(false);
  });

  it("Add point at the top of the scale takes a free temperature instead of duplicating 100 (A-149)", async () => {
    const top: FanMode = {
      mode: "curve",
      source: { type: "cpu" },
      points: [
        { temp_c: 30, percent: 30 },
        { temp_c: 100, percent: 100 },
      ],
    };
    await page({ cpu_fan: top });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      return {} as never;
    });
    fireEvent.click(screen.getByRole("button", { name: "Add point" }));
    await waitFor(() => expect(sent.some((m) => m.mode === "curve" && m.points.length === 3)).toBe(true));
    const added = sent.find((m) => m.mode === "curve" && m.points.length === 3);
    if (added?.mode !== "curve") throw new Error("no curve sent");
    const temps = added.points.map((p) => p.temp_c);
    expect(new Set(temps).size).toBe(temps.length);
    expect(temps.every((t) => t > 30 && t < 100 || t === 30 || t === 100)).toBe(true);
  });

  it("a poll landing while a curve write is in flight does not rewind the undo baseline (#916 A-289)", async () => {
    await page({ cpu_fan: CURVE });
    const sent: FanMode[] = [];
    let releaseFirst: () => void = () => {};
    const firstHeld = new Promise<void>((resolve) => {
      releaseFirst = resolve;
    });
    let calls = 0;
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      calls += 1;
      if (calls === 1) await firstHeld;
      return {} as never;
    });
    const point = () => screen.getByRole("slider", { name: "Point 1: 30 °C" });
    const bump = () => fireEvent.keyDown(point(), { key: "ArrowUp" });
    const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

    bump(); // 30 -> 31: committed, waiting for its debounce timer.
    await wait(300); // The timer fires: the 31 write is sent and held in flight.
    await waitFor(() => expect(sent).toHaveLength(1));
    bump(); // 31 -> 32: committed locally, not yet sent.

    // A poll confirming the first write (31) lands while 32 is still unsent.
    service.modes.cpu_fan = {
      ...CURVE,
      points: CURVE.points.map((p, i) => (i === 0 ? { ...p, percent: 31 } : p)),
    };
    act(() => {
      patchSnap({ fans: answer() });
    });
    bump(); // 32 -> 33: its undo snapshot must be 32, never the poll's stale 31.

    releaseFirst();
    fireEvent.click(await screen.findByRole("button", { name: "Undo the move of point 1" }));
    await wait(300);
    const lastCurve = [...sent].reverse().find((m) => m.mode === "curve");
    expect(lastCurve?.mode === "curve" && lastCurve.points[0]?.percent).toBe(32);
  });

  it("a write whose refresh fails does not rewind the undo baseline to the stale status (#916 review)", async () => {
    await page({ cpu_fan: CURVE });
    const sent: FanMode[] = [];
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      sent.push(mode);
      service.modes.cpu_fan = mode;
      return {} as never;
    });
    // The status read right after the first write fails once: the page still shows 30 afterwards.
    const answering = api.fans.bind(api);
    let failRefresh = false;
    vi.spyOn(api, "fans").mockImplementation(async () => {
      if (failRefresh) {
        failRefresh = false;
        throw new Error("the status did not answer");
      }
      return answering();
    });
    const point = () => screen.getByRole("slider", { name: "Point 1: 30 °C" });
    const bump = () => fireEvent.keyDown(point(), { key: "ArrowUp" });
    const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

    failRefresh = true;
    bump(); // 30 -> 31: committed, its debounce sends it, the refresh after it fails.
    await waitFor(() => expect(sent).toHaveLength(1));
    await wait(150); // The failed refresh lands and the write settles.

    bump(); // 31 -> 32: its undo snapshot must be 31, the value the write saved, never the stale 30.
    await waitFor(() => expect(sent).toHaveLength(2));
    await wait(300); // The 32 write's own timer and refresh settle.
    fireEvent.click(await screen.findByRole("button", { name: "Undo the move of point 1" }));
    await wait(300);
    const lastCurve = [...sent].reverse().find((m) => m.mode === "curve");
    expect(lastCurve?.mode === "curve" && lastCurve.points[0]?.percent).toBe(31);
  });

  it("a refused curve write re-syncs the undo baseline to the service curve (#916 round 2)", async () => {
    await page({ cpu_fan: CURVE });
    const attempts: FanMode[] = [];
    let refuseNext = true;
    vi.spyOn(api, "patchFanHeader").mockImplementation(async (_h: string, mode: FanMode) => {
      attempts.push(mode);
      if (refuseNext) {
        refuseNext = false;
        throw new Error("the curve was refused");
      }
      service.modes.cpu_fan = mode;
      return {} as never;
    });
    const point = () => screen.getByRole("slider", { name: "Point 1: 30 °C" });
    const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
    const percentField = () => {
      const input = screen.getByLabelText("Point 1 percent") as HTMLInputElement;
      fireEvent.focus(input);
      return input;
    };

    // 30 -> 31 is refused: the draft snaps back to the service's 30.
    fireEvent.keyDown(point(), { key: "ArrowUp" });
    await waitFor(() => expect(attempts).toHaveLength(1));
    await waitFor(() => expect(percentField().value).toBe("30"));
    await wait(150); // The snap-back settles.

    // The next commit, in one step to 35: its undo snapshot must be the service's 30, never the
    // refused 31 the draft briefly held.
    const input = await screen.findByLabelText("Point 1 percent");
    fireEvent.change(input, { target: { value: "35" } });
    fireEvent.blur(input);
    await waitFor(() =>
      expect(attempts.some((m) => m.mode === "curve" && m.points[0]?.percent === 35)).toBe(true),
    );
    await wait(300); // The 35 write's refresh settles.

    fireEvent.click(await screen.findByRole("button", { name: "Undo the move of point 1" }));
    await waitFor(() => {
      const lastCurve = [...attempts].reverse().find((m) => m.mode === "curve");
      expect(lastCurve?.mode === "curve" && lastCurve.points[0]?.percent).toBe(30);
    });
  });

  it("a fan at 0 RPM under a curve is Stopped, and the panel sentence follows the measured duty", async () => {
    await page({ cpu_fan: CURVE });
    const fans = getSnap().fans!;
    act(() => {
      patchSnap({
        fans: {
          ...fans,
          headers: fans.headers.map((h) => (h.id === "cpu_fan" ? { ...h, rpm: 0, pwm_percent: 0 } : h)),
        },
      });
    });
    await waitFor(() => expect(screen.getAllByText("Stopped").length).toBeGreaterThan(0));
    const region = document.querySelector("[data-slot='fan-status-reason']")!;
    expect(region.textContent).toMatch(/The curve asks for \d+%; this header is at 0%\./);
    expect(region.textContent).not.toContain("nothing is overriding it");
  });

  it("a stopped curve fan with no temperature reading names no percentage (A-290)", async () => {
    await page({ cpu_fan: CURVE });
    const fans = getSnap().fans!;
    act(() => {
      patchSnap({
        fans: {
          ...fans,
          temps: fans.temps.map((t) => ({ ...t, celsius: null })),
          headers: fans.headers.map((h) => (h.id === "cpu_fan" ? { ...h, rpm: 0, pwm_percent: 0 } : h)),
        },
      });
    });
    await waitFor(() => expect(screen.getAllByText("Stopped").length).toBeGreaterThan(0));
    const region = document.querySelector("[data-slot='fan-status-reason']")!;
    expect(region.textContent).toContain("The curve has no temperature reading; this header is at 0%.");
    expect(region.textContent).not.toMatch(/curve asks for \d+%/);
  });

  it("a fan at 0 RPM is not called Stopped when its duty is unread or BIOS took it back", async () => {
    for (const change of [{ pwm_percent: null }, { pwm_percent: 0, on_bios: true }]) {
      cleanup();
      await page({ cpu_fan: CURVE });
      const fans = getSnap().fans!;
      act(() => {
        patchSnap({
          fans: {
            ...fans,
            headers: fans.headers.map((h) => (h.id === "cpu_fan" ? { ...h, rpm: 0, ...change } : h)),
          },
        });
      });
      await waitFor(() => expect(getSnap().fans!.headers.find((h) => h.id === "cpu_fan")!.rpm).toBe(0));
      expect(screen.queryAllByText("Stopped")).toHaveLength(0);
      const region = document.querySelector("[data-slot='fan-status-reason']");
      expect(region?.textContent ?? "").not.toMatch(/this header is at 0%/);
    }
  });

  it("fixed duty is labelled by role: set to, and running at", async () => {
    await page({ cpu_fan: { mode: "fixed", percent: 40 } });
    expect(await screen.findByText(/Set to 40%/)).toBeTruthy();
    expect(screen.getByText(/Running at/)).toBeTruthy();
  });

  it("Saved stands beside the keys after a save and clears on the next change", async () => {
    await page({ cpu_fan: CURVE });
    vi.spyOn(api, "putFanProfile").mockResolvedValue({ name: "Default", headers: {}, rev: 9 } as never);
    fireEvent.click(screen.getByRole("button", { name: "Save Default" }));
    expect(await screen.findByText("Saved")).toBeTruthy();
    const fans = getSnap().fans!;
    act(() => {
      patchSnap({
        fans: {
          ...fans,
          headers: fans.headers.map((h) => (h.id === "cpu_fan" ? { ...h, mode: { mode: "fixed", percent: 77 } as FanMode } : h)),
        },
      });
    });
    await waitFor(() => expect(screen.queryByText("Saved")).toBeNull());
  });
});
