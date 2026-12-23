// The Devices row model (#715): one test per line of the spec's device-type and status tables.

import { describe, expect, it } from "vitest";
import { ROW_STATUS, deviceRows, holdOrder, inOrder, type RowStatus, type RowsInput } from "@/lib/deviceRows";
import type { ChainSetupState } from "@/proto/ChainSetupState";
import type { ChainView } from "@/proto/ChainView";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { Light } from "@/proto/Light";
import type { LightView } from "@/proto/LightView";
import type { ZoneInfo } from "@/proto/ZoneInfo";

function zone(index: number, name: string, leds: number, extra: Partial<ZoneInfo> = {}): ZoneInfo {
  return { index, name, kind: { type: "linear" }, led_count: leds, min_leds: 0, max_leds: 300, resizable: false, ...extra };
}

function device(id: string, over: Partial<DeviceInfo> = {}): DeviceInfo {
  return {
    id,
    name: id,
    vendor: "Acme",
    kind: "gpu",
    adapter: "openrgb",
    adapter_index: 0,
    serial: "",
    location: "",
    connected: true,
    zones: [zone(0, "Zone", 16)],
    ...over,
  };
}

function light(deviceId: string, z: number, leds: number, over: Partial<Light> = {}, label = "label"): LightView {
  return {
    light: { id: `${deviceId}#z${z}`, device_id: deviceId, zone_index: z, arrangement: "strip", reversed: false, ...over },
    led_count: leds,
    connected: true,
    label: over.name ?? label,
  };
}

function chain(deviceId: string, z: number, state: ChainSetupState, leds: number, parts: LightView[] = []): ChainView {
  return {
    device_id: deviceId,
    device_name: deviceId,
    zone_index: z,
    zone_name: "h",
    state,
    leds,
    min_leds: 0,
    max_leds: 300,
    parts,
  };
}

const rowsOf = (input: Partial<RowsInput> & Pick<RowsInput, "devices">) =>
  deviceRows({ lights: [], chains: [], ...input }).flatMap((g) => g.rows);

const stick = (id: string, addr: string, over: Partial<DeviceInfo> = {}) =>
  device(id, {
    name: "ENE DRAM",
    vendor: "ENE",
    kind: "dram",
    location: `I2C: address ${addr}`,
    zones: [zone(0, "DRAM", 8)],
    ...over,
  });

const hub = (id: string, zoneName: string) =>
  device(id, { name: "Lian Li UNI FAN", vendor: "Lian Li", kind: "other", zones: [zone(0, zoneName, 40)] });

/** The board with its four headers; `sizes` are the zones' LED counts. */
const board = (sizes = [0, 120, 120, 120], over: Partial<DeviceInfo> = {}) =>
  device("msi", {
    name: "MSI MYSTIC LIGHT",
    vendor: "MSI",
    kind: "motherboard",
    zones: ["JAF", "JARGB 1", "JARGB 2", "JARGB 3"].map((n, i) => zone(i, n, sizes[i]!, { resizable: true })),
    ...over,
  });

describe("the row of each device type", () => {
  it("an OpenRGB light: name, kind and maker, LEDs, connected", () => {
    const [row] = rowsOf({ devices: [device("g", { name: "ASUS TUF Gaming", vendor: "ASUS" })] });
    expect(row).toMatchObject({ title: "ASUS TUF Gaming", sub: "Graphics card · ASUS", count: "16 LEDs", status: "connected" });
  });

  it("a board with several headers counts them", () => {
    const [row] = rowsOf({ devices: [board()] });
    expect(row).toMatchObject({ type: "board", title: "MSI MYSTIC LIGHT", sub: "Motherboard · MSI", count: "4 headers", status: "connected" });
  });

  it("counts the zones of a device that is not all headers as lights", () => {
    const [row, first] = rowsOf({ devices: [device("g", { zones: [zone(0, "Logo", 2), zone(1, "Side", 8)] })] });
    expect(row?.count).toBe("2 lights");
    expect(first).toMatchObject({ type: "light", depth: 1, title: "Logo", sub: "g" });
  });

  it("headers: never set up, size unknown, empty, set up", () => {
    const part = (i: number) => light("msi", 1, 14, { id: `p${i}`, name: `Fan ${i}`, kind: "fan", arrangement: "ring" });
    const rows = rowsOf({
      devices: [board([0, 28, 120, 120])],
      chains: [
        chain("msi", 0, "not_set_up", 0),
        chain("msi", 1, "set_up", 28, [part(1), part(2)]),
        chain("msi", 2, "not_set_up", 120),
        chain("msi", 3, "empty", 120),
      ],
    });
    const of = (title: string) => rows.find((r) => r.title === title);
    expect(of("JAF")).toMatchObject({ type: "header", sub: "ARGB header", count: "Size unknown", status: "not_set_up" });
    expect(of("JARGB 2")).toMatchObject({ sub: "ARGB header", count: "120 LEDs", status: "not_set_up" });
    expect(of("JARGB 3")).toMatchObject({ sub: "ARGB header", count: null, status: "nothing_plugged_in" });
    expect(of("JARGB 1")).toMatchObject({ sub: "ARGB header · 2 devices", count: "28 LEDs", status: "connected" });
    expect(of("Fan 1")).toMatchObject({ type: "part", depth: 2, sub: "Fan", count: "14 LEDs", status: null });
    expect(rows.map((r) => r.title)).toEqual(["MSI MYSTIC LIGHT", "JAF", "JARGB 1", "Fan 1", "Fan 2", "JARGB 2", "JARGB 3"]);
  });

  it("mirrored devices are one part, shown many times", () => {
    const one = light("msi", 1, 8, { id: "p", name: "Fan", kind: "fan", copies: 8 });
    const rows = rowsOf({ devices: [board([0, 8, 120, 120])], chains: [chain("msi", 1, "set_up", 8, [one])] });
    expect(rows.find((r) => r.title === "JARGB 1")).toMatchObject({ sub: "ARGB header · 8 alike devices", count: "8 LEDs" });
    expect(rows.find((r) => r.title === "Fan")).toMatchObject({ sub: "Shown 8 times", count: "8 LEDs", status: null });
  });

  it("a device whose one zone is a header keeps its own name and takes the header's status", () => {
    const strip = device("n", { name: "NZXT Hue 2 Strip", vendor: "NZXT", kind: "led_strip", zones: [zone(0, "Channel 1", 30, { resizable: true })] });
    const [row] = rowsOf({ devices: [strip], chains: [chain("n", 0, "not_set_up", 30)] });
    expect(row).toMatchObject({ type: "header", title: "NZXT Hue 2 Strip", sub: "Light strip · NZXT", status: "not_set_up" });
  });

  it("hubs that share a name are titled by their zone, with the device on the second line", () => {
    const rows = rowsOf({ devices: [hub("a", "Front fan"), hub("b", "Floor fan")] });
    expect(rows.map((r) => [r.title, r.sub, r.name])).toEqual([
      ["Front fan", "Lian Li UNI FAN", "Front fan"],
      ["Floor fan", "Lian Li UNI FAN", "Floor fan"],
    ]);
  });

  it("sticks that nothing else tells apart keep the address in the second line and the name", () => {
    const rows = rowsOf({ devices: [stick("a", "0x71"), stick("b", "0x73")] });
    expect(rows.map((r) => [r.title, r.sub, r.name])).toEqual([
      ["ENE DRAM", "Memory · ENE · 0x71", "ENE DRAM 0x71"],
      ["ENE DRAM", "Memory · ENE · 0x73", "ENE DRAM 0x73"],
    ]);
  });

  it("numbers twins that have no address at all", () => {
    const rows = rowsOf({ devices: [device("a", { name: "Twin" }), device("b", { name: "Twin" })] });
    expect(rows.map((r) => r.name)).toEqual(["Twin #1", "Twin #2"]);
  });

  it("the person's own name is the title, and needs no address", () => {
    const rows = rowsOf({
      devices: [stick("a", "0x71"), stick("b", "0x73")],
      lights: [light("a", 0, 8, { name: "Left stick" })],
    });
    expect(rows.map((r) => [r.title, r.sub])).toEqual([
      ["Left stick", "Memory · ENE"],
      ["ENE DRAM", "Memory · ENE"],
    ]);
  });

  it("one and two LEDs, a matrix, and a light not sized", () => {
    const rows = rowsOf({
      devices: [
        device("k", { kind: "keyboard", zones: [zone(0, "K", 1, { kind: { type: "single" } })] }),
        device("m", { kind: "microphone", zones: [zone(0, "M", 2, { kind: { type: "single" } })] }),
        device("x", { zones: [zone(0, "X", 6, { kind: { type: "matrix", width: 3, height: 2, map: [] } })] }),
        device("u", { zones: [zone(0, "U", 0)] }),
      ],
    });
    expect(rows.map((r) => r.count)).toEqual(["1 LED", "2 LEDs", "6 LEDs", "Size unknown"]);
  });

  it("a device with no zones lists no lights and no count", () => {
    const [row] = rowsOf({ devices: [device("z", { zones: [] })] });
    expect(row).toMatchObject({ count: null, status: "no_lights", sub: "Graphics card · Acme" });
  });

  it("a device not answering says to check it, and keeps its last count", () => {
    const rows = rowsOf({ devices: [stick("c", "0x75", { connected: false }), stick("a", "0x71"), stick("b", "0x73")] });
    expect(rows[0]).toMatchObject({
      sub: "Memory · 0x75. Check it is plugged in",
      name: "ENE DRAM 0x75",
      count: "8 LEDs",
      status: "not_answering",
    });
  });

  it("an absent device with a title of its own needs only the advice", () => {
    const [row] = rowsOf({ devices: [stick("c", "0x75", { connected: false })] });
    expect(row).toMatchObject({ sub: "Check it is plugged in", name: "ENE DRAM" });
  });

  it("two absent twins keep their addresses", () => {
    const rows = rowsOf({ devices: [stick("a", "0x71", { connected: false }), stick("b", "0x73", { connected: false })] });
    expect(rows.map((r) => r.sub)).toEqual([
      "Memory · 0x71. Check it is plugged in",
      "Memory · 0x73. Check it is plugged in",
    ]);
  });

  it("two absent devices of one name and different kinds never read alike", () => {
    const rows = rowsOf({
      devices: [
        device("a", { name: "Twin", connected: false }),
        device("b", { name: "Twin", kind: "mouse", vendor: "Other", connected: false }),
      ],
    });
    expect(rows.map((r) => [r.sub, r.name])).toEqual([
      ["Graphics card · Acme. Check it is plugged in", "Twin, Graphics card · Acme"],
      ["Mouse · Other. Check it is plugged in", "Twin, Mouse · Other"],
    ]);
  });

  it("a hub whose zone has no name is numbered, never untitled", () => {
    const rows = rowsOf({ devices: [hub("a", "Front fan"), hub("b", "")] });
    expect(rows.map((r) => r.title)).toEqual(["Front fan", "Lian Li UNI FAN 2"]);
    const [, first] = rowsOf({ devices: [device("g", { zones: [zone(0, "", 2), zone(1, "Side", 8)] })] });
    expect(first?.title).toBe("g 1");
  });
});

describe("one status per row, the highest that applies", () => {
  const every = new Set(["n#z0"]);
  const strip = (over: Partial<DeviceInfo> = {}) => device("n", { zones: [zone(0, "C", 30, { resizable: true })], ...over });
  const status = (d: DeviceInfo, over: Partial<RowsInput>): RowStatus | null =>
    rowsOf({ devices: [d], lights: [light("n", 0, 30)], ...over })[0]!.status;
  const notSetUp = [chain("n", 0, "not_set_up", 30)];
  const empty = [chain("n", 0, "empty", 30)];
  const all = { notSaved: every, blinking: every, cameBack: { n: true } };

  it("goes down the spec's table", () => {
    expect(status(strip({ connected: false }), { ...all, chains: notSetUp })).toBe("not_answering");
    expect(status(strip(), { ...all, chains: notSetUp })).toBe("not_saved");
    expect(status(strip(), { blinking: every, cameBack: { n: true }, chains: notSetUp })).toBe("blinking");
    expect(status(strip(), { cameBack: { n: true }, chains: notSetUp })).toBe("not_set_up");
    expect(status(strip(), { cameBack: { n: true }, chains: empty })).toBe("nothing_plugged_in");
    expect(status(device("n", { zones: [] }), { cameBack: { n: true } })).toBe("no_lights");
    expect(status(strip(), { cameBack: { n: true } })).toBe("back");
    expect(status(strip(), {})).toBe("connected");
  });

  it("gives a device on a header only its own", () => {
    const part = light("n", 0, 30, { id: "p", name: "Fan 1" });
    const rows = (over: Partial<RowsInput>) => rowsOf({ devices: [strip()], chains: [chain("n", 0, "set_up", 30, [part])], lights: [part], ...over });
    expect(rows({ cameBack: { n: true } }).map((r) => r.status)).toEqual(["back", null]);
    expect(rows({ notSaved: new Set(["p"]) }).map((r) => r.status)).toEqual(["connected", "not_saved"]);
    expect(rows({ blinking: new Set(["p"]) }).map((r) => r.status)).toEqual(["connected", "blinking"]);
  });

  it("has the spec's words", () => {
    expect(Object.values(ROW_STATUS).map((s) => s.words)).toEqual([
      "Not answering",
      "Not saved",
      "Blinking",
      "Not set up",
      "Nothing plugged in",
      "No lights listed",
      "Back just now",
      "Connected",
    ]);
  });
});

describe("the order held while the page is open", () => {
  const gpu = (connected = true) => device("gpu", { connected });
  const mouse = (connected = true) => device("mouse", { kind: "mouse", connected });
  const ram = device("ram", { kind: "dram" });
  const ids = (held: readonly string[], devices: DeviceInfo[]) => inOrder(held, devices).map((d) => d.id);

  it("starts with what is not answering, then by kind", () => {
    expect(holdOrder([], [gpu(), mouse(false), ram])).toEqual(["mouse", "ram", "gpu"]);
  });

  it("keeps each row where it is when a device reconnects or drops", () => {
    const held = holdOrder([], [gpu(), mouse(false), ram]);
    expect(holdOrder(held, [gpu(false), mouse(), ram])).toBe(held);
    expect(ids(held, [gpu(false), mouse(), ram])).toEqual(["mouse", "ram", "gpu"]);
  });

  it("puts a new device in its place without moving the others past each other", () => {
    const held = holdOrder([], [mouse(), gpu()]);
    expect(holdOrder(held, [mouse(), gpu(), ram])).toEqual(["ram", "gpu", "mouse"]);
  });

  it("returns a device that left the list to the place it had", () => {
    const held = holdOrder([], [ram, gpu(), mouse()]);
    expect(ids(holdOrder(held, [ram, mouse()]), [ram, mouse()])).toEqual(["ram", "mouse"]);
    expect(ids(held, [mouse(), ram, gpu()])).toEqual(["ram", "gpu", "mouse"]);
  });
});
