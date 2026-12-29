import { describe, expect, it } from "vitest";
import { doneCount, fitsTwoLines, setupFinished, setupRows, type SetupFacts } from "@/lib/setup";
import type { FansStatus } from "@/proto/FansStatus";
import type { Status } from "@/proto/Status";

// The checklist's rows (#579, R4): derived from the latest answers, with "can't check" and "not on
// this PC" kept apart from "not yet".

const status = (over: Partial<Status> = {}): Status =>
  ({
    devices_connected: 3,
    devices_total: 4,
    conflicts: [],
    openrgb: "connected",
    service: "connected",
    active_scene: { id: "main", name: "Main" },
    active_effects: ["aurora"],
    onboarding_complete: false,
    ...over,
  }) as Status;

const fans = (over: Partial<FansStatus> = {}): FansStatus =>
  ({
    chip: "NCT6687D-R @ 0xA20",
    chip_checked: true,
    chip_problem: null,
    headers: [
      { id: "cpu", available: true, rpm: 900 },
      { id: "sys1", available: true, rpm: null },
      { id: "sys2", available: false, rpm: 700 },
    ],
    ...over,
  }) as FansStatus;

const read = (over: Partial<SetupFacts> = {}) =>
  setupRows({ status: status(), fans: fans(), fansError: null, effects: null, ...over });

const row = (rows: ReturnType<typeof read>, id: string) => rows.find((r) => r.id === id)!;

describe("the setup rows", () => {
  it("are four, in one order, whatever is known", () => {
    const ids = ["lights", "scene", "effect", "fans"];
    expect(read().map((r) => r.id)).toEqual(ids);
    expect(read({ status: null, fans: null }).map((r) => r.id)).toEqual(ids);
  });

  it("lights nothing when the daemon has not answered", () => {
    const rows = read({ status: null, fans: null });
    expect(rows.map((r) => r.state)).toEqual(["unknown", "unknown", "unknown", "unknown"]);
    expect(row(rows, "lights").value).toBe("—");
    expect(setupFinished(rows)).toBe(false);
  });

  it("counts the lights as N of M", () => {
    expect(row(read(), "lights")).toMatchObject({ state: "done", value: "3 of 4" });
  });

  it("says not yet for no lights, and can't check while the light engine is not up", () => {
    const none = status({ devices_connected: 0 });
    expect(row(read({ status: none }), "lights")).toMatchObject({ state: "todo", value: "No devices found" });
    for (const openrgb of ["connecting", "down"] as const) {
      expect(row(read({ status: { ...none, openrgb } }), "lights").state).toBe("unknown");
    }
  });

  it("does not tick a stale device count while the light engine is not answering", () => {
    for (const openrgb of ["connecting", "down"] as const) {
      // The fake OpenRGB server can send no packets at all while the daemon still holds the
      // devices it saw earlier: a number that is not fresh is not a tick (#579).
      const stale = status({ openrgb, devices_connected: 3, devices_total: 4 });
      expect(row(read({ status: stale }), "lights").state).toBe("unknown");
    }
  });

  it("holds the lights row back while SignalRGB runs", () => {
    const rows = read({ status: status({ conflicts: [{ kind: "signal_rgb", process: true, service: false }] }) });
    expect(row(rows, "lights").state).toBe("todo");
    expect(row(rows, "lights").value).toBe("SignalRGB has your lights. Quit it from its tray icon.");
  });

  it("words the SignalRGB row from the conflict's process and service flags", () => {
    const value = (process: boolean, service: boolean) =>
      row(read({ status: status({ conflicts: [{ kind: "signal_rgb", process, service }] }) }), "lights").value;
    expect(value(true, false)).toBe("SignalRGB has your lights. Quit it from its tray icon.");
    expect(value(false, true)).toBe("SignalRGB has your lights. Stop its background service.");
    expect(value(true, true)).toBe("SignalRGB has your lights. Quit both app and service.");
    // A service-only conflict has no tray icon to quit from.
    expect(value(false, true)).not.toContain("tray");
  });

  it("says why the scene is not playing in safe start", () => {
    const safe = { active: true, reason: "crash_loop", unclean_streak: 3 } as Status["safe_start"];
    expect(row(read({ status: status({ safe_start: safe }) }), "scene")).toMatchObject({
      state: "todo",
      value: "The last 3 runs did not end cleanly.",
    });
  });

  it("reads the scene: playing, none, empty, and a daemon from before scenes", () => {
    expect(row(read(), "scene")).toMatchObject({ state: "done", value: "Main" });
    expect(row(read({ status: status({ active_scene: null }) }), "scene").state).toBe("todo");
    expect(row(read({ status: status({ active_effects: [] }) }), "scene").state).toBe("todo");
    expect(row(read({ status: status({ active_scene: undefined }) }), "scene").state).toBe("unknown");
  });

  it("ticks the effect row only for an effect the person chose", () => {
    expect(row(read(), "effect")).toMatchObject({
      state: "todo",
      value: "Aurora, the first-run effect",
      why: "Pick any other effect on Scenes to tick this.",
    });
    // With nothing playing there is no Aurora to explain.
    expect(row(read({ status: status({ active_effects: [] }) }), "effect").why).toBe(
      "Pick one for a group on Scenes.",
    );
    // The hello's own wave is the app's, not a choice.
    expect(row(read({ status: status({ active_effects: ["onboard-hello"] }) }), "effect").state).toBe("todo");
    const chosen = read({
      status: status({ active_effects: ["aurora", "fire"] }),
      effects: [{ id: "fire", name: "Fire" }] as SetupFacts["effects"],
    });
    expect(row(chosen, "effect")).toMatchObject({ state: "done", value: "Fire" });
  });

  it("says what the graphics fans do without a motherboard chip (#925)", () => {
    const headers = [{ id: "gpu_fan1", available: true, rpm: null }] as FansStatus["headers"];
    const noChip = { chip: "NVML 1 fans", chip_problem: "pawn_io_unavailable" as const, headers };
    expect(row(read({ fans: fans(noChip) }), "fans").value).toContain("Graphics fans stay automatic");
    expect(row(read({ fans: fans({ ...noChip, gpu_fans_without_board: true }) }), "fans").state).toBe("done");
  });

  it("counts only the headers that answer", () => {
    expect(row(read(), "fans")).toMatchObject({ state: "done", value: "1 header answering" });
  });

  it("reads #580: not checked is can't check, a chip problem is not on this PC", () => {
    expect(row(read({ fans: fans({ chip_checked: false }) }), "fans").state).toBe("unknown");
    for (const chip_problem of ["pawn_io_unavailable", "chip_not_found"] as const) {
      expect(row(read({ fans: fans({ chip: null, chip_problem }) }), "fans").state).toBe("absent");
    }
    expect(row(read({ status: status({ service: "down" }) }), "fans").state).toBe("unknown");
    expect(row(read({ fans: null, fansError: "503" }), "fans").state).toBe("unknown");
  });

  it("never has a value longer than the row's two lines, whatever the names are", () => {
    const long = ["x".repeat(40), "The living room desk and shelf at night!", "灯".repeat(40)];
    const cases: Partial<SetupFacts>[] = [
      { status: status({ conflicts: [{}] as Status["conflicts"] }) },
      { status: status({ devices_connected: 0, openrgb: "connecting" }) },
      { status: status({ devices_connected: 0, openrgb: "down" as Status["openrgb"] }) },
      { status: status({ devices_connected: 999, devices_total: 999 }) },
      { status: status({ safe_start: { active: true, reason: "unclean_once", unclean_streak: 1 } }) },
      { status: status({ safe_start: { active: true, reason: "crash_loop", unclean_streak: 4294967295 } }) },
      { status: status({ service: "down" }) },
      { fans: fans({ chip: null, chip_problem: "pawn_io_unavailable" }) },
      { fans: fans({ chip: null, chip_problem: "chip_not_found" }) },
      { fans: fans({ chip_checked: false }) },
      ...long.flatMap((name) => [
        { status: status({ active_scene: { id: "main", name } }) },
        { status: status({ active_scene: { id: "main", name }, active_effects: [] }) },
        {
          status: status({ active_effects: ["mine"] }),
          effects: [{ id: "mine", name }] as SetupFacts["effects"],
        },
      ]),
    ];
    for (const over of cases) {
      for (const r of read(over)) {
        expect(fitsTwoLines(r.value), r.value).toBe(true);
        expect(fitsTwoLines(r.why), r.why).toBe(true);
      }
    }
  });

  it("shows a name whole when it fits, and a shorter sentence when it cannot", () => {
    const scene = (name: string) => row(read({ status: status({ active_scene: { id: "main", name } }) }), "scene").value;
    expect(scene("Evening desk and shelf")).toBe("Evening desk and shelf");
    expect(scene("x".repeat(40))).toBe("Your scene is playing");
    const chosen = read({
      status: status({ active_effects: ["mine"] }),
      effects: [{ id: "mine", name: "An effect name that runs on far past two lines of the row" }] as SetupFacts["effects"],
    });
    expect(row(chosen, "effect").value).toBe("Your pick is playing");
  });

  it("gives a done row only its name and value, and a not-done row a next step", () => {
    const done = read({ status: status({ active_effects: ["fire"] }) });
    expect(done.every((r) => r.state === "done")).toBe(true);
    for (const r of done) expect(r.why, r.id).toBe("");

    const notDone = read({ status: status({ devices_connected: 0 }) });
    const lights = row(notDone, "lights");
    expect(lights.state).toBe("todo");
    expect(lights.why).toBe("Plug in a light, or try another USB port.");
    for (const r of notDone.filter((x) => x.state === "todo")) expect(r.why, r.id).toBeTruthy();
    for (const r of notDone) expect(r.why, r.id).not.toMatch(/what the app is for|other half of the app|It is your PC|makes the whole PC react/);
  });

  it("says what to do on every row that cannot be ticked yet", () => {
    expect(row(read({ status: null, fans: null }), "lights").why).toBe("Wait for canvas-rgb to answer.");
    expect(row(read({ status: status({ openrgb: "connecting" }) }), "lights").why).toBe("Wait a moment.");
    expect(row(read({ status: status({ openrgb: "down" as Status["openrgb"] }) }), "lights").why).toBe(
      "Wait for the engine to answer.",
    );
    expect(
      row(read({ status: status({ conflicts: [{ kind: "signal_rgb", process: true, service: false }] }) }), "lights").why,
    ).toBe("Press Check again after you quit it.");
    expect(
      row(read({ status: status({ safe_start: { active: true, reason: "user_chose", unclean_streak: 0 } }) }), "scene").why,
    ).toBe("Restart canvas-rgb normally to use your scene.");
    expect(row(read({ status: status({ active_scene: null }) }), "scene").why).toBe("Open Scenes and turn on a scene.");
    expect(row(read({ status: status({ active_effects: [] }) }), "scene").why).toBe("Pick an effect for it on Scenes.");
    expect(row(read(), "effect").why).toBe("Pick any other effect on Scenes to tick this.");
    expect(row(read({ status: status({ active_effects: [] }) }), "effect").why).toBe("Pick one for a group on Scenes.");
    expect(row(read({ status: status({ service: "down" }) }), "fans").why).toBe("Wait for the fan service to answer.");
    expect(row(read({ fans: null, fansError: "503" }), "fans").why).toBe("Try again in a moment.");
    expect(row(read({ fans: fans({ chip_checked: false }) }), "fans").why).toBe("Restart canvas-rgb to check it.");
    expect(row(read({ fans: fans({ chip: null }) }), "fans").why).toBe("Open Fans to check what it found.");
    expect(row(read({ fans: fans({ headers: [] }) }), "fans").why).toBe(
      "Plug your fans into the headers, then check Fans.",
    );
  });

  it("is finished when every row that can be done is done", () => {
    const chosen = status({ active_effects: ["fire"] });
    expect(setupFinished(read())).toBe(false);
    expect(setupFinished(read({ status: chosen }))).toBe(true);
    expect(setupFinished(read({ status: chosen, fans: fans({ chip_checked: false }) }))).toBe(true);
    const noChip = fans({ chip: null, chip_problem: "chip_not_found" });
    expect(setupFinished(read({ status: chosen, fans: noChip }))).toBe(true);
    expect(doneCount(read({ status: chosen }))).toBe(4);
  });
});
