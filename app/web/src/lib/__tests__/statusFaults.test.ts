import { describe, expect, it } from "vitest";
import { problems } from "@/lib/status";
import type { Fault } from "@/proto/Fault";
import type { Status } from "@/proto/Status";

function fault(over: Partial<Fault> = {}): Fault {
  return {
    kind: "fan_chip",
    key: "0123456789abcdef",
    affected: "Fan headers can't be driven.",
    fix: "Install PawnIO, then restart the PC.",
    dismissed: false,
    ...over,
  };
}

function status(over: Partial<Status> = {}): Status {
  return {
    active_scene: null,
    conflicts: [],
    faults: [],
    openrgb: "connected",
    service: "connected",
    power: "paused",
    parked: false,
    fps_measured: 30,
    fps_target: 30,
    devices_connected: 0,
    ...over,
  } as unknown as Status;
}

describe("hardware notes in the strip (#580 R2, R14, R15)", () => {
  it("feeds every fault into problems, including a dismissed one", () => {
    const active = fault();
    const dismissed = fault({ kind: "open_rgb_down", key: "fedcba9876543210", dismissed: true });
    const list = problems(status({ faults: [active, dismissed] }), null);
    expect(list.filter((p) => p.fault).map((p) => p.text)).toEqual([
      active.affected,
      dismissed.affected,
    ]);
    expect(list.filter((p) => p.fault).length).toBe(2);
  });

  it("keeps OpenRGB down when faults is empty and keeps Fan control off", () => {
    const list = problems(status({ openrgb: "down", service: "down", faults: [] }), null);
    expect(list.some((p) => p.text === "OpenRGB down")).toBe(true);
    expect(list.some((p) => p.text === "Fan control off")).toBe(true);
  });

  it("does not call an unchecked or connecting state a fault", () => {
    const list = problems(status({ openrgb: "connecting" }), null);
    expect(list.some((p) => p.fault)).toBe(false);
    expect(list.map((p) => p.text)).toEqual(["OpenRGB connecting"]);
  });

  it("counts two notes even when one was dismissed", () => {
    const list = problems(status({ faults: [fault(), fault({ dismissed: true, key: "1111111111111111" })] }), null);
    expect(list.filter((p) => p.fault).length).toBe(2);
  });
});

describe("an older daemon without faults (C4)", () => {
  it("keeps the old OpenRGB down entry when faults is absent", () => {
    const old = status({ openrgb: "down" });
    delete (old as { faults?: unknown }).faults;
    const list = problems(old, null);
    expect(list.some((p) => p.text === "OpenRGB down")).toBe(true);
  });

  it("keeps OpenRGB down when a fault array is present and empty", () => {
    const list = problems(status({ openrgb: "down", faults: [] }), null);
    expect(list.some((p) => p.text === "OpenRGB down")).toBe(true);
  });

  it("drops the plain OpenRGB down entry only when faults already carries open_rgb_down", () => {
    const openRgbFault = fault({ kind: "open_rgb_down", affected: "OpenRGB is not answering." });
    const list = problems(status({ openrgb: "down", faults: [openRgbFault] }), null);
    expect(list.some((p) => p.text === "OpenRGB down")).toBe(false);
    expect(list.some((p) => p.text === openRgbFault.affected)).toBe(true);
  });

  it("does not hide OpenRGB down when faults has only another kind or a device is away", () => {
    const list = problems(
      status({
        openrgb: "down",
        faults: [fault()],
        devices_total: 4,
        devices_connected: 3,
      }),
      null,
    );
    expect(list.some((p) => p.text === "OpenRGB down")).toBe(true);
    expect(list.some((p) => p.text === "1 device not connected")).toBe(true);
  });
});

describe("status.ts problems() combinations", () => {
  const openrgbStates = ["connected", "connecting", "down"] as const;
  const serviceStates = ["connected", "connecting", "down"] as const;
  const faultVariants = [
    { name: "absent", value: undefined },
    { name: "empty", value: [] as Fault[] },
    { name: "other", value: [fault()] },
    { name: "open_rgb_down", value: [fault({ kind: "open_rgb_down", affected: "OpenRGB fault note" })] },
    { name: "open_rgb_down_dismissed", value: [fault({ kind: "open_rgb_down", affected: "OpenRGB fault note", dismissed: true })] },
  ] as const;
  const cases = openrgbStates.flatMap((openrgb) =>
    serviceStates.flatMap((service) =>
      faultVariants.flatMap((fv) =>
        [0, 1].map((away) => ({ openrgb, service, fv, away })),
      ),
    ),
  );

  it.each(cases)(
    "openrgb=$openrgb service=$service faults=$fv.name away=$away",
    ({ openrgb, service, fv, away }) => {
      const s = status({
        openrgb,
        service,
        devices_total: 5,
        devices_connected: 5 - away,
      });
      if (fv.value === undefined) delete (s as { faults?: unknown }).faults;
      else s.faults = [...fv.value];

      const list = problems(s, null);
      const texts = list.map((p) => p.text);
      const hasOpenRgbFault = fv.name === "open_rgb_down" || fv.name === "open_rgb_down_dismissed";

      if (openrgb === "down") {
        if (hasOpenRgbFault) {
          expect(texts).not.toContain("OpenRGB down");
          expect(texts).toContain("OpenRGB fault note");
        } else {
          expect(texts).toContain("OpenRGB down");
        }
      } else {
        expect(texts).not.toContain("OpenRGB down");
      }

      if (openrgb === "connecting") expect(texts).toContain("OpenRGB connecting");
      else expect(texts).not.toContain("OpenRGB connecting");

      if (service === "down") expect(texts).toContain("Fan control off");
      else expect(texts).not.toContain("Fan control off");

      if (service === "connecting") expect(texts).toContain("Fan service connecting");
      else expect(texts).not.toContain("Fan service connecting");

      if (away > 0) expect(texts).toContain("1 device not connected");
      else expect(texts).not.toContain("1 device not connected");
    },
  );

  it("handles daemon-down, engine-down, and starting states", () => {
    expect(problems(null, "down").map((p) => p.text)).toEqual(["Background service not running"]);
    expect(problems(null, "engine").map((p) => p.text)).toEqual(["Engine not answering"]);
    expect(problems(null, null).map((p) => p.text)).toEqual(["Background service starting"]);
  });

  it("keeps connecting states visible beside dark scenes, unread scenes, and slow fps", () => {
    const list = problems(
      status({
        openrgb: "connecting",
        service: "connecting",
        power: "running",
        fps_measured: 12,
        fps_target: 30,
      }),
      null,
      { dark: 2, unread: true },
    );
    const texts = list.map((p) => p.text);
    expect(texts).toContain("2 groups dark");
    expect(texts).toContain("Scenes not read");
    expect(texts).toContain("Running slow");
    expect(texts).toContain("OpenRGB connecting");
    expect(texts).toContain("Fan service connecting");
  });
});

describe("saved file set aside notes (#909 A-200)", () => {
  it("labels a set-aside file note as Saved file, never Fan chip", () => {
    const setAside = fault({
      kind: "saved_file_set_aside",
      key: "2222222222222222",
      affected: "config.toml could not be read and was reset.",
      cause: "It was damaged or written by a newer version of canvas-rgb, so defaults were used.",
      fix: "The old file is kept as config.toml.20261224-235000.corrupt in the canvas-rgb settings folder.",
      dismissed: false,
    });
    const list = problems(status({ faults: [setAside] }), null);
    expect(list).toHaveLength(1);
    expect(list[0]?.short).toBe("Saved file");
    expect(list[0]?.tone).toBe("warn");
    expect(list[0]?.kind).toBe("saved_file_set_aside");
    expect(list[0]?.fix).toContain("config.toml.20261224-235000.corrupt");
  });
});
