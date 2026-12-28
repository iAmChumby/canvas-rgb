// The raw logs are not scrubbed, so their folder buttons are in Help only, and say so (#1119).

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RecoveryKeys } from "@/components/RecoveryKeys";
import { HelpView } from "@/views/HelpView";

vi.mock("@/lib/endpoints", () => ({
  api: {
    about: vi.fn(() => new Promise(() => {})),
    aboutReport: vi.fn(() => new Promise(() => {})),
    setSafeStart: vi.fn(),
    unknownDevices: vi.fn(async () => ({ devices: [], other: [] })),
    hardware: vi.fn(async () => ({ board: null, rows: [] })),
  },
}));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/help/",
}));

globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

afterEach(cleanup);

const RAW = /open (service )?logs/i;

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    if (e.name === "__tests__") return [];
    const path = join(dir, e.name);
    return e.isDirectory() ? sources(path) : /\.tsx?$/.test(e.name) ? [path] : [];
  });
}

describe("the raw log folders (#1119)", () => {
  it("are in Help, both labeled and warned about", () => {
    render(<HelpView />);
    expect(screen.getByText("Raw logs (not scrubbed)")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open logs folder (not scrubbed)" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open service logs (not scrubbed)" })).toBeTruthy();
    expect(screen.getByText(/Do not post them publicly\. Use Save diagnostics instead\./)).toBeTruthy();
  });

  it("are not on the down screens' keys", () => {
    render(<RecoveryKeys title="canvas-rgb is not answering" />);
    expect(screen.queryByRole("button", { name: RAW })).toBeNull();
    expect(screen.getByRole("button", { name: "Save diagnostics" })).toBeTruthy();
  });

  it("are opened from nowhere else in the editor", () => {
    const callers = sources(join(process.cwd(), "src"))
      .filter((p) => !/[\\/]lib[\\/]host\.ts$/.test(p))
      .filter((p) => /open(Service)?LogsFolder\b/.test(readFileSync(p, "utf8")))
      .map((p) => p.split(/[\\/]/).pop());
    expect(callers).toEqual(["RawLogsPanel.tsx"]);
  });
});
