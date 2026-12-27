import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  buildDeviceRequestUrl,
  buildReportUrl,
  defaultDeviceRequestDetails,
  REPORT_URL_MAX,
} from "@/lib/reportUrl";
import type { AboutReport } from "@/proto/AboutReport";
import type { UnknownDevice } from "@/proto/UnknownDevice";

function report(over: Partial<AboutReport> = {}): AboutReport {
  return {
    markdown: "not used by the URL builder",
    version: "0.20.0",
    windows: "Windows 11 Pro 10.0.26100",
    hardware: "RGB things",
    other_rgb_apps: "none seen",
    ...over,
  } as AboutReport;
}

describe("the Report issue URL (#575 R7, P1)", () => {
  it("stays under the cap on a worst-case report and drops hardware first", () => {
    const huge = report({ hardware: "device ".repeat(2000) });
    const built = buildReportUrl(huge, `Error shown: ${"a".repeat(9000)}`);
    expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
    expect(built.droppedHardware).toBe(true);
    expect(new URL(built.url).searchParams.has("hardware")).toBe(false);
    expect(built.truncated).toBe(true);
    expect(built.whatHappened).toContain("(truncated)");
  });

  it("keeps every field when the report fits", () => {
    const built = buildReportUrl(report(), "The device did not answer.");
    expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
    expect(built.droppedHardware).toBe(false);
    expect(built.truncated).toBe(false);
    const params = new URL(built.url).searchParams;
    expect(params.get("template")).toBe("bug_report.yml");
    expect(params.get("version")).toBe("0.20.0");
    expect(params.get("what-happened")).toContain("Error shown: The device did not answer.");
    for (const never of ["logs", "steps", "expected", "status"]) expect(params.has(never)).toBe(false);
  });

  it("never takes what-happened from a plain local Error", () => {
    const built = buildReportUrl(report(), null);
    expect(built.whatHappened).toBe("");
  });

  it("scrubs device ids from the text copied into the URL", () => {
    const built = buildReportUrl(report(), "openrgb:SERIAL-42 did not answer");
    expect(built.whatHappened).toContain("the device did not answer");
    expect(built.url).not.toContain("SERIAL-42");
  });

  it("takes every part of a many-part device id out of the URL and the copied text", () => {
    const built = buildReportUrl(report(), "royuan:3151:4015 and eightbitdo-ultimate-2:2dc8 did not answer.");
    expect(built.whatHappened).toContain("Error shown: the device and the device did not answer.");
    for (const part of ["royuan", "3151", "4015", "eightbitdo", "2dc8"]) {
      expect(built.url).not.toContain(part);
      expect(built.clipboardText).not.toContain(part);
    }
  });

  it("measures encoded length, not characters, for CJK, newlines and emoji", () => {
    const cases = [
      buildReportUrl(report({ hardware: "設".repeat(3000) }), "x".repeat(500)),
      buildReportUrl(report({ hardware: "\n".repeat(3000) }), "x".repeat(500)),
      buildReportUrl(report({ hardware: "😀".repeat(3000) }), "x".repeat(500)),
      buildReportUrl(report({ hardware: "ok", other_rgb_apps: "other ".repeat(4000) }), "y".repeat(500)),
    ];
    for (const built of cases) {
      expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
      expect(() => new URL(built.url)).not.toThrow();
      // No half of a surrogate pair survives: every emoji is whole or gone.
      expect(/(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(built.url)).toBe(false);
    }
    // Newlines cost three encoded characters each, so a 3000-newline report must be cut.
    expect(cases[1]!.droppedHardware).toBe(true);
    // An oversized other-rgb-apps field is cut too, not left in the address.
    expect(new URL(cases[3]!.url).searchParams.get("other-rgb-apps")?.length).toBeLessThan(4000 * 6);
  });

  it("never throws and always fits for random Unicode strings", () => {
    const alphabet = ["a", " ", "\n", "設", "😀", "!", "&", "%", "ı", "𝄞", "\uD800"];
    let seed = 12345;
    const next = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff);
    for (let i = 0; i < 200; i++) {
      const pick = (n: number) => Array.from({ length: n }, () => alphabet[next() % alphabet.length]).join("");
      const built = buildReportUrl(
        report({ hardware: pick(next() % 60), other_rgb_apps: pick(next() % 60), windows: pick(5), version: pick(5) }),
        pick(next() % 60),
      );
      expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
      expect(() => new URL(built.url)).not.toThrow();
    }
  });
});

describe("bug_report.yml matches the report URL (#1120)", () => {
  const form = readFileSync(resolve(process.cwd(), "../../.github/ISSUE_TEMPLATE/bug_report.yml"), "utf8").replace(
    /\r\n/g,
    "\n",
  );
  const blocks = form.split(/\n  - type:/).slice(1);
  const fields = blocks
    .map((block) => {
      const id = block.match(/^\s+id:\s*([a-z0-9-]+)\s*$/m)?.[1];
      if (!id) return null;
      const required = /^\s+required:\s*true\s*$/m.test(block);
      return { id, required };
    })
    .filter((f): f is { id: string; required: boolean } => f !== null);

  it("requires only what-happened and includes an optional checks field", () => {
    expect(fields.filter((f) => f.required).map((f) => f.id)).toEqual(["what-happened"]);
    expect(fields.find((f) => f.id === "checks")).toEqual({ id: "checks", required: false });
    expect(fields.find((f) => f.id === "status")).toBeUndefined();
  });

  it("never asks for PowerShell or raw log folder paths", () => {
    expect(form).not.toMatch(/powershell/i);
    expect(form).not.toMatch(/%LOCALAPPDATA%/i);
    expect(form).not.toMatch(/%ProgramData%/i);
    expect(form).toMatch(/Save diagnostics/i);
    // GitHub takes no attachment in a field with `render`, and the zip goes in `logs`.
    expect(blocks.find((b) => /id:\s*logs/.test(b))).not.toMatch(/render:/);
    expect(form).toMatch(/SECURITY\.md/);
  });

  it("defines every query parameter emitted by buildReportUrl", () => {
    const ids = new Set(fields.map((f) => f.id));
    const params = [...new URL(buildReportUrl(report(), "Something broke.", "[Problem] a: b").url).searchParams.keys()].filter(
      (key) => key !== "template",
    );
    expect(params.length).toBeGreaterThan(0);
    for (const param of params) {
      expect(ids.has(param), `missing id: ${param} in bug_report.yml`).toBe(true);
    }
  });
});

describe("what Fix a problem found (#1140)", () => {
  it("goes in the checks field", () => {
    const built = buildReportUrl(report(), null, "[Problem] A: b\n  Next: c");
    expect(new URL(built.url).searchParams.get("checks")).toBe("[Problem] A: b\n  Next: c");
    expect(built.clipboardText).toContain("Next: c");
    expect(built.shortenedChecks).toBe(false);
  });

  it("gives way after the hardware, stays under the cap, and is whole in the copy", () => {
    const long = "[Problem] something long\n".repeat(600);
    const built = buildReportUrl(report({ hardware: "device ".repeat(600) }), null, long);
    expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
    expect(built.droppedHardware).toBe(true);
    expect(built.shortenedChecks).toBe(true);
    expect(new URL(built.url).searchParams.get("checks")).toContain("(shortened)");
    expect(built.clipboardText).toContain(long.trimEnd());
  });

  it("scrubs device ids", () => {
    const built = buildReportUrl(report(), null, "openrgb:SERIAL-77 is missing");
    expect(built.url).not.toContain("SERIAL-77");
    expect(built.clipboardText).not.toContain("SERIAL-77");
  });
});

describe("the device support request URL (#1162)", () => {
  const sample: UnknownDevice = {
    vid: 0x1234,
    pid: 0x0abc,
    release: 0x0201,
    interfaces: [
      { interface: 0, usage_page: 0x0001, usage: 0x0006 },
      { interface: 2, usage_page: 0xff00, usage: 0x0002 },
    ],
    product: "Glow Board Pro",
    bus: "usb",
    in_openrgb: null,
  };

  it("fills the template fields without Vendor or support it?: and leaves maker for the person", () => {
    const built = buildDeviceRequestUrl(sample);
    expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
    const params = new URL(built.url).searchParams;
    expect(params.get("template")).toBe("device_support.yml");
    expect(params.get("device")).toBe("Glow Board Pro");
    expect(params.has("vendor")).toBe(false);
    expect(params.get("vid-pid")).toBe("VID_1234&PID_0ABC");
    expect(params.get("leds-zones")).toBe("unknown");
    expect(params.get("openrgb")).toBe("I have not checked");
    expect(params.get("notes")).toContain("0x0201");
    expect(params.get("notes")).toContain("USB");
    expect(params.get("notes")).toContain("0xFF00");
    expect(built.clipboardText).not.toContain("support it?:");
    expect(built.clipboardText).toContain("Does OpenRGB support it? I have not checked");
  });

  it("omits any word or line the person deletes from the editable box", () => {
    const planted = `${defaultDeviceRequestDetails(sample)}\nSECRETWORD-123`;
    expect(buildDeviceRequestUrl(sample, { details: planted }).url).toContain("SECRETWORD-123");

    const edited = planted
      .replace("SECRETWORD-123", "")
      .split("\n")
      .filter((line) => !line.startsWith("USB VID:PID:") && !line.startsWith("LED count and zones:"))
      .join("\n");
    const built = buildDeviceRequestUrl(sample, { device: "My Board", vendor: "Acme", details: edited });
    const params = new URL(built.url).searchParams;
    expect(built.url).not.toContain("SECRETWORD-123");
    expect(built.clipboardText).not.toContain("SECRETWORD-123");
    expect(params.has("vid-pid")).toBe(false);
    expect(params.has("leds-zones")).toBe(false);
    expect(built.clipboardText).toContain("Maker: Acme");
    expect(built.clipboardText).not.toContain("VID_1234&PID_0ABC");
  });

  it("never carries a serial, path or container id even if passed in an untyped object", () => {
    const sneaky = {
      ...sample,
      serial: "FAKE-SERIAL-9999",
      path: "\\\\?\\HID#VID_1234&PID_0ABC#fake-path",
      container_id: "{deadbeef-1234-5678-9abc-def012345678}",
    } as unknown as UnknownDevice;
    const built = buildDeviceRequestUrl(sneaky);
    expect(built.url).not.toContain("FAKE-SERIAL-9999");
    expect(built.url).not.toContain("fake-path");
    expect(built.url).not.toContain("deadbeef");
    expect(built.clipboardText).not.toContain("FAKE-SERIAL-9999");
    expect(built.clipboardText).not.toContain("fake-path");
    expect(built.clipboardText).not.toContain("deadbeef");
  });

  it("scrubs device ids and stays under REPORT_URL_MAX", () => {
    const huge = {
      ...sample,
      product: "openrgb:SECRET-42 " + "A".repeat(4000),
      interfaces: Array.from({ length: 400 }, (_, i) => ({ interface: i, usage_page: 0xff00, usage: i })),
    };
    const built = buildDeviceRequestUrl(huge);
    expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
    expect(built.url).not.toContain("SECRET-42");
    expect(built.shortened.length).toBeGreaterThan(0);
    expect(built.clipboardText).toContain("A".repeat(100));
  });

  it("matches every field and openrgb option in device_support.yml", () => {
    const form = readFileSync(
      resolve(process.cwd(), "../../.github/ISSUE_TEMPLATE/device_support.yml"),
      "utf8",
    ).replace(/\r\n/g, "\n");
    const ids = new Set([...form.matchAll(/^\s+id:\s*([a-z0-9-]+)\s*$/gm)].map((m) => m[1]));
    const params = [...new URL(buildDeviceRequestUrl(sample, { vendor: "Acme" }).url).searchParams.keys()].filter(
      (k) => k !== "template",
    );
    for (const p of params) {
      expect(ids.has(p), `missing id: ${p} in device_support.yml`).toBe(true);
    }
    for (const inOpenRgb of [null, true, false]) {
      const val = new URL(buildDeviceRequestUrl({ ...sample, in_openrgb: inOpenRgb }).url).searchParams.get("openrgb")!;
      expect(form, `openrgb option ${val} missing from device_support.yml`).toContain(`- "${val}"`);
    }
  });
});
