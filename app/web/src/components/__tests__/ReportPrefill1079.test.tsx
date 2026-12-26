import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildReportUrl, REPORT_URL_MAX } from "@/lib/reportUrl";
import type { AboutReport } from "@/proto/AboutReport";

// #1079: with the service down, Report issue carries the board, the graphics card and the known
// RGB apps the tray read, not "not collected". The tray command is faked here.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const prefill = {
  version: "0.25.0",
  windows: "Windows 11 Home 10.0.26300",
  hardware:
    "- Motherboard: Micro-Star International Co., Ltd. PRO B850-P WIFI (MS-7E56)\n" +
    "- Graphics card: NVIDIA GeForce RTX 5070 Ti; AMD Radeon(TM) Graphics\n" +
    "- Lights and devices: not collected (this report was made without the background service)",
  other_rgb_apps: "- SignalRGB: installed, not seen running\n- OpenRGB: running, may be canvas-rgb's own",
};

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/",
}));

vi.mock("@/lib/host", async (original) => ({
  ...(await original<typeof import("@/lib/host")>()),
  isDemo: () => false,
  reportPrefill: vi.fn(async () => prefill),
  openExternal: vi.fn(async () => undefined),
}));

afterEach(() => cleanup());

async function previewText(): Promise<string> {
  const pre = await screen.findByLabelText("Report issue preview");
  return pre.textContent ?? "";
}

describe("Report issue with the service down", () => {
  it("RecoveryKeys shows the board, card and RGB apps the tray read", async () => {
    const { RecoveryKeys } = await import("@/components/RecoveryKeys");
    render(<RecoveryKeys title="The service is not running" />);
    fireEvent.click(screen.getByRole("button", { name: "Report issue" }));
    const text = await previewText();
    expect(text).toContain("windows: Windows 11 Home 10.0.26300");
    expect(text).toContain("Motherboard: Micro-Star International Co., Ltd. PRO B850-P WIFI (MS-7E56)");
    expect(text).toContain("Graphics card: NVIDIA GeForce RTX 5070 Ti; AMD Radeon(TM) Graphics");
    expect(text).toContain("Lights and devices: not collected (this report was made without the background service)");
    expect(text).toContain("SignalRGB: installed, not seen running");
    expect(text).not.toContain("daemon not running");
    expect(text).not.toContain("Windows_NT");
  });

  it("CrashScreen carries the same facts", async () => {
    const { CrashScreen } = await import("@/components/CrashScreen");
    render(<CrashScreen title="The editor hit an error" hint="Reload" error={new Error("boom")} />);
    fireEvent.click(screen.getByRole("button", { name: "Report issue" }));
    const text = await previewText();
    expect(text).toContain("Motherboard: Micro-Star International Co., Ltd. PRO B850-P WIFI (MS-7E56)");
    expect(text).toContain("OpenRGB: running, may be canvas-rgb's own");
  });
});

describe("the address cap with the new text", () => {
  const apps = Array.from({ length: 13 }, (_, i) => `- Known app number ${i + 1}: installed; a copy is running, may be canvas-rgb's own`).join("\n");
  const report = (over: Partial<AboutReport> = {}): AboutReport => ({
    markdown: "",
    version: prefill.version,
    windows: prefill.windows,
    hardware: prefill.hardware,
    other_rgb_apps: apps,
    ...over,
  });

  it("stays at or under the cap with every field long", () => {
    const built = buildReportUrl(report({ hardware: prefill.hardware + "\n" + "- Extra device | vendor | mouse | hid | 1d57:fa60\n".repeat(60) }), "x".repeat(800));
    expect(built.url.length).toBeLessThanOrEqual(REPORT_URL_MAX);
    expect(() => new URL(built.url)).not.toThrow();
  });

  it("carries the other RGB apps into the copied text", () => {
    const built = buildReportUrl(report(), null);
    expect(built.clipboardText).toContain("Other RGB apps: - Known app number 1");
  });
});
