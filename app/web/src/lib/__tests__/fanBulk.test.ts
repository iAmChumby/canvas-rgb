import { describe, expect, it, vi } from "vitest";
import { TACH_ONLY_WHY, UNREAD_DUTY_WHY, applyBulk, canDrive, headerModeLabel, isUnavailable } from "@/lib/fanBulk";
import type { FanHeaderStatus } from "@/proto/FanHeaderStatus";
import type { FansStatus } from "@/proto/FansStatus";

// Issue #128: a header the board does not route is never ticked and never sent in bulk.

const header = (id: string, available = true): FanHeaderStatus =>
  ({
    id,
    label: id,
    rpm: 900,
    pwm_percent: 30,
    mode: { mode: "bios" },
    on_bios: true,
    override_reason: null,
    available,
  }) as FanHeaderStatus;

describe("canDrive", () => {
  it("is false for a header that is not on this board", () => {
    expect(canDrive(header("sys_fan5", false))).toBe(false);
    expect(canDrive(header("sys_fan1"))).toBe(true);
  });

  it("isUnavailable only for unavailable headers", () => {
    expect(isUnavailable(header("sys_fan5", false))).toBe(true);
    expect(isUnavailable(header("sys_fan1"))).toBe(false);
  });
});

describe("headerModeLabel", () => {
  it("calls a tach-only header 'no control' everywhere, never 'BIOS'", () => {
    const tach = header("pump_fan2");
    tach.label = "Pump fan 2 (tach only)";
    expect(headerModeLabel(tach)).toBe("no control");
    expect(headerModeLabel(header("sys_fan2"))).toBe("BIOS");
    const fixed = header("sys_fan3");
    fixed.mode = { mode: "fixed", percent: 40 };
    expect(headerModeLabel(fixed)).toBe("Fixed 40%");
  });
});

describe("applyBulk", () => {
  it("never sends an unavailable header and reports it skipped", async () => {
    const fans = {
      headers: [header("sys_fan1"), header("sys_fan5", false)],
      floor_percent: 20,
    } as unknown as FansStatus;
    const write = vi.fn(async () => "sent" as const);
    const out = await applyBulk(fans.headers, { kind: "fixed", percent: 50 }, fans, write);
    expect(write).toHaveBeenCalledTimes(1);
    expect(write).toHaveBeenCalledWith("sys_fan1", { mode: "fixed", percent: 50 }, expect.any(Function));
    const unavailable = out.find((o) => o.id === "sys_fan5");
    expect(unavailable?.state).toBe("skipped");
    expect(unavailable?.detail).toMatch(/Not on this board/);
    expect(out.find((o) => o.id === "sys_fan1")?.state).toBe("applied");
  });

  it("names a header with an unread duty as unread, and a daemon-labelled tach-only header as tach only (#279)", async () => {
    const unread = { ...header("cpu_fan"), pwm_percent: null } as FanHeaderStatus;
    const tach = { ...header("pump_fan2"), label: "Pump fan 2 (tach only)", pwm_percent: null } as FanHeaderStatus;
    const fans = { headers: [unread, tach], floor_percent: 20 } as unknown as FansStatus;
    const write = vi.fn(async () => "sent" as const);
    const out = await applyBulk(fans.headers, { kind: "fixed", percent: 50 }, fans, write);
    expect(write).not.toHaveBeenCalled();
    expect(out.find((o) => o.id === "cpu_fan")?.detail).toBe(UNREAD_DUTY_WHY);
    expect(out.find((o) => o.id === "pump_fan2")?.detail).toBe(TACH_ONLY_WHY);
  });

  it("names the fan service, not the daemon, for a header handed back to BIOS (#730)", async () => {
    const handed = {
      ...header("cpu_fan"),
      mode: { mode: "fixed", percent: 60 },
      on_bios: true,
      override_reason: "the board is too hot",
    } as unknown as FanHeaderStatus;
    const fans = { headers: [handed], floor_percent: 20 } as unknown as FansStatus;
    const write = vi.fn(async () => "sent" as const);
    const out = await applyBulk([handed], { kind: "fixed", percent: 50 }, fans, write);
    expect(write).not.toHaveBeenCalled();
    expect(out[0]?.detail).toBe("The fan service handed this header back to BIOS: the board is too hot. It was left as it is.");
  });

  it("does not say it handed back a header on a board it only reads (#1085)", async () => {
    const read = {
      ...header("cpu_fan"),
      mode: { mode: "fixed", percent: 60 },
      on_bios: true,
      override_reason: "the fan layout is not confirmed yet",
    } as unknown as FanHeaderStatus;
    const fans = { headers: [read], floor_percent: 20, read_only: true } as unknown as FansStatus;
    const write = vi.fn(async () => "sent" as const);
    const out = await applyBulk([read], { kind: "fixed", percent: 50 }, fans, write);
    expect(write).not.toHaveBeenCalled();
    expect(out[0]?.detail).toBe("canvas-rgb only reads this header: the fan layout is not confirmed yet. It was left as it is.");
  });

  it("still sends BIOS to a header with no duty reading: it is the way back from Fixed or Curve (#279)", async () => {
    const stuck = { ...header("cpu_fan"), pwm_percent: null, mode: { mode: "fixed", percent: 60 }, on_bios: false } as FanHeaderStatus;
    const fans = { headers: [stuck], floor_percent: 20 } as unknown as FansStatus;
    const write = vi.fn(async () => "sent" as const);
    const out = await applyBulk(fans.headers, { kind: "bios" }, fans, write);
    expect(write).toHaveBeenCalledWith("cpu_fan", { mode: "bios" }, expect.any(Function));
    expect(out.find((o) => o.id === "cpu_fan")?.state).toBe("applied");
  });
});
