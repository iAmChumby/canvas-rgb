import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The store's one way to the daemon. The tests here answer it themselves, so an answer can be
// slow, late or never.

const { api } = vi.hoisted(() => ({
  api: {
    status: vi.fn(),
    fans: vi.fn(),
    devices: vi.fn(),
    effects: vi.fn(),
    render: vi.fn(),
    settings: vi.fn(),
    displays: vi.fn(),
    patterns: vi.fn(),
    scenes: { list: vi.fn() },
    lights: { list: vi.fn() },
    chains: { list: vi.fn() },
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

import {
  getSnap,
  patchSnap,
  refreshChains,
  refreshDevices,
  refreshDisplays,
  refreshEffects,
  refreshFans,
  refreshLights,
  refreshPatterns,
  refreshScenes,
  refreshSettings,
  refreshStatus,
  retryEffects,
  retryScenes,
} from "@/lib/store";
import { ApiFailure } from "@/lib/errors";

const STATUS = { version: "0.2.0", devices_connected: 3, devices_total: 4 };

/** Two patterns, as `GET /patterns` answers them: the whole document, colours and all. */
const PATTERNS = [
  {
    id: "pattern:Intake",
    built_on: { led_count: 2, arrangement: "ring" },
    frames: [{ colors: ["#ff0000", "#000000"], hold: 0 }],
    motion: { type: "none" },
  },
  {
    id: "pattern:Underglow",
    built_on: { led_count: 2, arrangement: "strip" },
    frames: [{ colors: ["#0000ff", "#00ff00"], hold: 0 }],
    motion: { type: "none" },
  },
];

describe("the store's answers", () => {
  beforeEach(() => {
    for (const fn of Object.values(api)) {
      if (typeof fn === "function") fn.mockReset();
    }
    api.scenes.list.mockReset();
    api.lights.list.mockReset();
    api.chains.list.mockReset();
    patchSnap({
      status: null,
      statusError: null,
      fans: null,
      fansError: null,
      devices: null,
      devicesError: null,
      devicesTotal: null,
      effects: null,
      effectsError: null,
      patterns: null,
      patternsError: null,
      settings: null,
      settingsError: null,
      displays: null,
      displaysError: null,
      pending: [],
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("keeps an answer that is slower than the poll", async () => {
    vi.useFakeTimers();
    // Every answer takes longer than the poll interval, so a newer request is always on its
    // way when the older one lands. The older one must still reach the page.
    api.status.mockImplementation(
      () =>
        new Promise((resolve) => {
          setTimeout(() => resolve(STATUS), 1500);
        }),
    );
    const poll = setInterval(() => {
      void refreshStatus();
    }, 1000);
    await vi.advanceTimersByTimeAsync(5000);
    clearInterval(poll);
    expect(getSnap().status).not.toBeNull();
  });

  it("breaks the fan history across a long absence, but not across one slow poll (A-266)", async () => {
    vi.useFakeTimers();
    api.fans.mockResolvedValue({ headers: [{ id: "cpu_fan", rpm: 1200 }] });
    await refreshFans();
    expect(getSnap().rpm["cpu_fan"]).toEqual([1200]);

    // One slow poll (about two poll intervals): no gap is drawn.
    await vi.advanceTimersByTimeAsync(2000);
    await refreshFans();
    expect(getSnap().rpm["cpu_fan"]).toEqual([1200, 1200]);

    // The window was hidden (or the daemon away) for ten minutes: the old readings are not
    // joined to the new one as if a minute apart; the gap stands between them.
    await vi.advanceTimersByTimeAsync(600_000);
    await refreshFans();
    const history = getSnap().rpm["cpu_fan"] ?? [];
    expect(history[history.length - 1]).toBe(1200);
    // Empty slots stand between the old readings and the new one: the line breaks there.
    expect(history[history.length - 2]).toBeNull();
    expect(history.includes(null)).toBe(true);
  });

  it("does not start a second load while the first one is running", async () => {
    let release!: () => void;
    api.effects.mockImplementation(
      () =>
        new Promise((resolve) => {
          release = () => resolve({ effects: [], active: null, failed: [] });
        }),
    );
    const first = retryEffects();
    const second = retryEffects();
    // The button cannot be pressed twice: one load is in flight, not two.
    expect(api.effects).toHaveBeenCalledTimes(1);
    release();
    await Promise.all([first, second]);
    expect(getSnap().pending).toEqual([]);
  });

  it("fills the patterns snapshot and a lost answer keeps the old list", async () => {
    api.patterns.mockResolvedValue({ patterns: PATTERNS });
    await refreshPatterns();
    expect(getSnap().patterns).toEqual(PATTERNS);
    expect(getSnap().patternsError).toBeNull();

    // A newer answer lands first, then the request before it fails: the list the newer answer
    // brought stays, and the old request's failure is not shown.
    let fail!: (e: unknown) => void;
    api.patterns.mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          fail = reject;
        }),
    );
    api.patterns.mockImplementationOnce(() => Promise.resolve({ patterns: [PATTERNS[0]] }));
    const late = refreshPatterns();
    await refreshPatterns();
    expect(getSnap().patterns).toEqual([PATTERNS[0]]);
    fail(new Error("the service is late and says no"));
    await late;
    expect(getSnap().patterns).toEqual([PATTERNS[0]]);
    expect(getSnap().patternsError).toBeNull();

    // A read that fails with nothing newer keeps the list and says why it is old.
    api.patterns.mockRejectedValueOnce(new Error("the service is gone"));
    await refreshPatterns();
    expect(getSnap().patterns).toEqual([PATTERNS[0]]);
    expect(getSnap().patternsError).toMatch(/gone/);
  });

  it("says the same plain sentence as Displays when the daemon has no scene, light or chain routes", async () => {
    // A fresh version clears the unsupported flags an earlier test set.
    api.status.mockResolvedValue({ ...STATUS, version: "0.15.0" });
    await refreshStatus();
    api.scenes.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/scenes"));
    api.lights.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/lights"));
    api.chains.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/chains"));

    await refreshScenes();
    await refreshLights();
    await refreshChains();

    expect(getSnap().scenesError).toBe(
      "This service is older than the scene support: it has no scene routes. Update canvas-rgb and the tray app.",
    );
    expect(getSnap().lightsError).toBe(
      "This service is older than the light support: it has no light routes. Update canvas-rgb and the tray app.",
    );
    expect(getSnap().chainsError).toBe(
      "This service is older than the chain support: it has no chain routes. Update canvas-rgb and the tray app.",
    );
  });

  it("stops asking a daemon without the scene routes until its version changes", async () => {
    // The first status read sets this daemon's version, so the test does not depend on an earlier
    // test having set one.
    api.status.mockResolvedValue(STATUS);
    await refreshStatus();
    api.scenes.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/scenes"));
    api.lights.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/lights"));

    await refreshScenes();
    await refreshLights();
    await refreshStatus();
    expect(api.scenes.list).toHaveBeenCalledTimes(1);
    expect(api.lights.list).toHaveBeenCalledTimes(1);

    // The poll asks again: a daemon that has no scene routes says the same.
    await refreshScenes();
    await refreshLights();
    expect(api.scenes.list).toHaveBeenCalledTimes(1);
    expect(api.lights.list).toHaveBeenCalledTimes(1);

    // A Try again asks again: the user says so.
    await retryScenes();
    expect(api.scenes.list).toHaveBeenCalledTimes(2);
    expect(api.lights.list).toHaveBeenCalledTimes(2);

    // A daemon that changed may have the routes.
    api.status.mockResolvedValue({ ...STATUS, version: "0.14.0" });
    await refreshStatus();
    await refreshScenes();
    await refreshLights();
    expect(api.scenes.list).toHaveBeenCalledTimes(3);
    expect(api.lights.list).toHaveBeenCalledTimes(3);
  });

  it("asks the scene routes again when the daemon comes back after a failed status read", async () => {
    api.status.mockResolvedValue(STATUS);
    await refreshStatus();
    api.scenes.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/scenes"));
    await refreshScenes();
    expect(api.scenes.list).toHaveBeenCalledTimes(1);

    // The daemon is down for one read, then answers again at the same version: a rebuilt dev
    // daemon keeps its version, and it may have the routes now.
    api.status.mockRejectedValueOnce(new Error("connection refused"));
    await refreshStatus();
    await refreshStatus();
    await refreshScenes();
    expect(api.scenes.list).toHaveBeenCalledTimes(2);
  });

  it("asks the scene routes again when the daemon restarted without a failed read", async () => {
    // A daemon restarted inside one poll gap answers every read, so no read fails, and a rebuilt
    // dev daemon keeps its version: only its frame count starts again from zero. The version
    // starts fresh here, so the test does not depend on an earlier one's gate.
    api.status.mockResolvedValue({ ...STATUS, version: "0.14.1", frames_rendered: 1_000_000 });
    await refreshStatus();
    api.scenes.list.mockRejectedValue(new ApiFailure(404, "not_found", "no route GET /api/v1/scenes"));
    await refreshScenes();
    expect(api.scenes.list).toHaveBeenCalledTimes(1);

    // The next read is answered by the daemon that replaced it: same version, frames from zero.
    api.status.mockResolvedValue({ ...STATUS, version: "0.14.1", frames_rendered: 40 });
    await refreshStatus();
    await refreshScenes();
    expect(api.scenes.list).toHaveBeenCalledTimes(2);
  });

  it("tells the daemon that is up from the daemon that is gone", async () => {
    // The daemon is up and its render engine is not answering (#241): a 503 with the
    // daemon's own words.
    api.status.mockRejectedValue(
      new ApiFailure(503, "service_unavailable", "the render engine is not answering"),
    );
    await refreshStatus();
    expect(getSnap().statusFault).toBe("engine");
    expect(getSnap().statusError).toBe("the render engine is not answering");

    // The daemon is not there at all: the call never reached it.
    api.status.mockRejectedValue(new ApiFailure(0, "unreachable", "canvas-rgb did not answer"));
    await refreshStatus();
    expect(getSnap().statusFault).toBe("down");

    // A read that works says so.
    api.status.mockResolvedValue(STATUS);
    await refreshStatus();
    expect(getSnap().statusFault).toBeNull();
  });
});

/**
 * Every area the store reads, with the answer it takes and the field a failure lands in.
 * One table, one test: a failure that arrives after a newer answer has landed must not be
 * shown, in any of the areas.
 */
const AREAS = [
  { name: "status", call: () => refreshStatus(), answer: STATUS, field: "statusError" },
  { name: "fans", call: () => refreshFans(), answer: { headers: [] }, field: "fansError" },
  { name: "devices", call: () => refreshDevices(), answer: { devices: [] }, field: "devicesError" },
  {
    name: "effects",
    call: () => refreshEffects(),
    answer: { effects: [], active: null, failed: [] },
    field: "effectsError",
  },
  {
    name: "patterns",
    call: () => refreshPatterns(),
    answer: { patterns: [] },
    field: "patternsError",
  },
  { name: "settings", call: () => refreshSettings(), answer: { fps: 30 }, field: "settingsError" },
  { name: "displays", call: () => refreshDisplays(), answer: [], field: "displaysError" },
] as const;

describe("the store's late failures", () => {
  beforeEach(() => {
    for (const fn of Object.values(api)) {
      if (typeof fn === "function") fn.mockReset();
    }
    patchSnap({
      statusError: null,
      fansError: null,
      devicesError: null,
      effectsError: null,
      patternsError: null,
      settingsError: null,
      displaysError: null,
    });
  });

  it.each(AREAS)("drops a late failure for the $name area", async (area) => {
    let fail!: (e: unknown) => void;
    api[area.name].mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          fail = reject;
        }),
    );
    api[area.name].mockImplementationOnce(() => Promise.resolve(area.answer));
    const late = area.call();
    // The newer answer lands first.
    await area.call();
    expect(getSnap()[area.field]).toBeNull();
    // The older one fails afterwards: it must not land on a page that has moved on.
    fail(new Error("the service is late and says no"));
    await late;
    expect(getSnap()[area.field]).toBeNull();
  });
});
