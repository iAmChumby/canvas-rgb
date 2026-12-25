import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import type { ConfigImported } from "@/proto/ConfigImported";
import type { EffectsResponse } from "@/proto/EffectsResponse";
import type { EffectDetail } from "@/proto/EffectDetail";

// The demo backend answers import and lists stock effects like the real daemon (#929):
// ConfigImported carries the fan-restore result, and ?state=stock seeds the same three
// built-in effects the app ships, read from the daemon's own stock files.

const lf = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");
const canon = (stem: string) => lf(`../../crates/canvas-daemon/stock-effects/${stem}.html`);

async function freshDemo(state: string) {
  vi.resetModules();
  window.history.replaceState({}, "", `/?state=${state}`);
  return import("@/lib/demo");
}

describe("the demo's config import (A-078)", () => {
  it("answers ConfigImported with the fan-restore result the editor reads", async () => {
    const demo = await freshDemo("");
    const answer = (await demo.demoRequest("POST", "/api/v1/config/import", {
      schema_version: 1,
      settings: {},
    })) as ConfigImported;
    expect(answer.ok).toBe(true);
    expect(answer.fans.restored).toBe(true);
  });
});

describe("the demo's stock effects (A-268)", () => {
  it("seeds the same three built-in effects the daemon ships, from the same files", async () => {
    const demo = await freshDemo("stock");
    const list = (await demo.demoRequest("GET", "/api/v1/effects", undefined)) as EffectsResponse;
    const ids = list.effects.map((e) => e.id);
    expect(ids).toContain("html:ink-drop");
    expect(ids).toContain("html:wet-smear");
    expect(ids).toContain("html:palette-knife");

    const detail = (await demo.demoRequest("GET", "/api/v1/effects/html:ink-drop", undefined)) as EffectDetail;
    const keys = detail.schema.properties.map((p) => p.key);
    expect(keys).toContain("water");
    expect(keys).toContain("ink1");
    expect(keys).toContain("curl");

    // The daemon's stock folder holds exactly these three: a fourth shipped effect fails
    // here until the generator and the demo's stem list grow with it.
    const onDisk = readdirSync(resolve(process.cwd(), "../../crates/canvas-daemon/stock-effects"))
      .filter((f) => f.endsWith(".html"))
      .map((f) => f.replace(/\.html$/, ""))
      .sort();
    expect(onDisk).toEqual(["ink-drop", "palette-knife", "wet-smear"]);

    for (const stem of ["ink-drop", "wet-smear", "palette-knife"]) {
      const source = (await demo.demoRequest("GET", `/api/v1/effects/html:${stem}/source`, undefined)) as {
        source: string;
        file_name: string;
      };
      expect(source.file_name).toBe(`${stem}.html`);
      expect(source.source.replace(/\r\n/g, "\n")).toBe(canon(stem));
    }
  });
});
