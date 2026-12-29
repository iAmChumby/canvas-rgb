import { afterEach, describe, expect, it, vi } from "vitest";
import type { DevicesResponse } from "@/proto/DevicesResponse";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { EffectsResponse } from "@/proto/EffectsResponse";
import type { FansStatus } from "@/proto/FansStatus";
import type { HardwareReport } from "@/proto/HardwareReport";
import type { PatternsResponse } from "@/proto/PatternsResponse";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import type { PeripheralsResponse } from "@/proto/PeripheralsResponse";
import type { ScenesResponse } from "@/proto/ScenesResponse";
import type { StacksResponse } from "@/proto/StacksResponse";
import type { UnknownDevicesResponse } from "@/proto/UnknownDevicesResponse";
import { stressName } from "@/lib/demoScenarios";

/** A fresh demo backend with the given query string, so state never leaks between tests. */
async function demoAt(search: string) {
  vi.resetModules();
  window.history.replaceState(null, "", `/${search}`);
  return import("@/lib/demo");
}

const get = async (demo: Awaited<ReturnType<typeof demoAt>>, path: string) =>
  demo.demoRequest("GET", `/api/v1${path}`, undefined);

/** Every name is 60 letters, in words or in one unbroken word. */
const isLong = (s: string) => {
  const letters = s.replace(/[^A-Za-z]/g, "");
  return letters.length === 60 && (s.includes(" ") || /^[A-Za-z]+$/.test(s));
};

afterEach(() => window.history.replaceState(null, "", "/"));

describe("the ?state=many sample data", () => {
  it("fills every list and mixes missing and stopped fans", async () => {
    const demo = await demoAt("?state=many");
    const devices = (await get(demo, "/devices")) as DevicesResponse;
    const fans = (await get(demo, "/fans")) as FansStatus;
    const scenes = (await get(demo, "/scenes")) as ScenesResponse;
    const effects = (await get(demo, "/effects")) as EffectsResponse;
    const presets = (await get(demo, "/effects/aurora")) as EffectDetail;
    const displays = (await get(demo, "/displays")) as DisplayStatus[];
    const stacks = (await get(demo, "/stacks")) as StacksResponse;
    const patterns = (await get(demo, "/patterns")) as PatternsResponse;

    expect(devices.devices).toHaveLength(30);
    expect(fans.headers).toHaveLength(20);
    expect(fans.headers.filter((h) => h.rpm === null).length).toBeGreaterThan(0);
    expect(fans.headers.filter((h) => h.rpm === 0 && h.pwm_percent === 0).length).toBeGreaterThan(0);
    expect(fans.headers.filter((h) => !h.available).length).toBeGreaterThan(0);
    expect(scenes.scenes).toHaveLength(25);
    const active = scenes.scenes.find((s) => s.id === scenes.active);
    expect(active?.groups).toHaveLength(20);
    expect(effects.effects.filter((e) => e.id.startsWith("custom:stress-"))).toHaveLength(40);
    expect(presets.user_presets).toHaveLength(20);
    expect(displays).toHaveLength(12);
    expect(fans.profiles).toHaveLength(10);
    expect(fans.active_profile).toBe("Default");
    expect(stacks.stacks).toHaveLength(15);
    expect(patterns.patterns).toHaveLength(15);
  });

  it("tells identical devices apart by their physical address or zone", async () => {
    const demo = await demoAt("?state=many");
    const devices = (await get(demo, "/devices")) as DevicesResponse;
    const names = devices.devices.map((d) => d.name);
    expect(new Set(names).size).toBe(names.length);
    expect(names.filter((n) => n.startsWith("ENE DRAM"))).toEqual([
      "ENE DRAM", "ENE DRAM (0x73)", "ENE DRAM (0x75)",
    ]);
    expect(names.filter((n) => n.startsWith("Lian Li UNI FAN"))).toEqual([
      "Lian Li UNI FAN", "Lian Li UNI FAN (Floor fan)", "Lian Li UNI FAN (Rear fan)",
    ]);
  });
});

describe("the ?state=long-names sample data", () => {
  it("gives every settable name 60 letters, some one unbroken word", async () => {
    const demo = await demoAt("?state=long-names");
    const devices = (await get(demo, "/devices")) as DevicesResponse;
    const fans = (await get(demo, "/fans")) as FansStatus;
    const scenes = (await get(demo, "/scenes")) as ScenesResponse;
    const effects = (await get(demo, "/effects")) as EffectsResponse;
    const presets = (await get(demo, "/effects/aurora")) as EffectDetail;
    const displays = (await get(demo, "/displays")) as DisplayStatus[];
    const stacks = (await get(demo, "/stacks")) as StacksResponse;
    const patterns = (await get(demo, "/patterns")) as PatternsResponse;
    const peripherals = (await get(demo, "/peripherals")) as PeripheralsResponse;
    const hardware = (await get(demo, "/hardware")) as HardwareReport;
    const unknown = (await get(demo, "/devices/unknown")) as UnknownDevicesResponse;

    for (const d of devices.devices) {
      expect(isLong(d.name)).toBe(true);
      expect(isLong(d.vendor)).toBe(true);
      for (const z of d.zones) expect(isLong(z.name)).toBe(true);
    }
    for (const h of fans.headers) expect(isLong(h.label)).toBe(true);
    for (const t of fans.temps) expect(isLong(t.label)).toBe(true);
    for (const p of fans.profiles) expect(isLong(p)).toBe(true);
    expect(isLong(fans.active_profile)).toBe(true);
    for (const s of scenes.scenes) {
      expect(isLong(s.name)).toBe(true);
      for (const g of s.groups) expect(isLong(g.name)).toBe(true);
    }
    for (const e of effects.effects) expect(isLong(e.name)).toBe(true);
    for (const p of presets.user_presets) expect(isLong(p.name)).toBe(true);
    for (const d of displays) expect(isLong(d.info.name)).toBe(true);
    for (const s of stacks.stacks) expect(isLong(s.name)).toBe(true);
    for (const p of patterns.patterns) expect(isLong(p.id.slice("pattern:".length))).toBe(true);
    for (const p of peripherals.peripherals) {
      expect(isLong(p.name)).toBe(true);
      expect(isLong(p.vendor)).toBe(true);
    }
    const detail = (await get(demo, `/peripherals/${String(peripherals.peripherals[0]!.id)}`)) as PeripheralDetail;
    for (const s of detail.schema.sections) {
      expect(isLong(s.title)).toBe(true);
      for (const prop of s.properties) expect(isLong(prop.label)).toBe(true);
    }
    expect(isLong(String(hardware.board))).toBe(true);
    for (const r of hardware.rows) expect(isLong(r.name)).toBe(true);
    for (const d of unknown.devices) expect(isLong(d.product)).toBe(true);

    // Some names are one unbroken 60-letter word, the rest are spaced words.
    const names = [...devices.devices.map((d) => d.name), ...scenes.scenes.map((s) => s.name)];
    expect(names.some((n) => !n.includes(" "))).toBe(true);
    expect(names.some((n) => n.includes(" "))).toBe(true);
    expect(stressName(0, true).length).toBe(60);
    expect(stressName(0, false).replace(/ /g, "").length).toBe(60);
  });
});

describe("the other states", () => {
  it("keeps the default sample data unchanged", async () => {
    const demo = await demoAt("?state=complete");
    const devices = (await get(demo, "/devices")) as DevicesResponse;
    const fans = (await get(demo, "/fans")) as FansStatus;
    const scenes = (await get(demo, "/scenes")) as ScenesResponse;
    const effects = (await get(demo, "/effects")) as EffectsResponse;
    const displays = (await get(demo, "/displays")) as DisplayStatus[];
    const stacks = (await get(demo, "/stacks")) as StacksResponse;
    const patterns = (await get(demo, "/patterns")) as PatternsResponse;

    expect(devices.devices).toHaveLength(13);
    expect(fans.headers).toHaveLength(11);
    expect(fans.headers.every((h) => h.label.length < 30)).toBe(true);
    expect(scenes.scenes).toHaveLength(3);
    expect(effects.effects.filter((e) => e.id.startsWith("custom:stress-"))).toHaveLength(0);
    expect(displays).toHaveLength(1);
    expect(fans.profiles).toEqual(["Default", "Quiet"]);
    expect(stacks.stacks).toHaveLength(0);
    expect(patterns.patterns).toHaveLength(0);
  });

  it("extends the long-names scene scenario to 60 letters", async () => {
    const demo = await demoAt("?state=long-names");
    const scenes = (await get(demo, "/scenes")) as ScenesResponse;
    const active = scenes.scenes.find((s) => s.id === scenes.active);
    expect(active?.groups[0]?.name.length).toBeGreaterThanOrEqual(60);
  });
});
