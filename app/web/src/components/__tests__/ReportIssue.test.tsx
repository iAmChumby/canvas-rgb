// Report a problem with one click (#1141): the zip's files are shown, then one press saves the
// zip, opens its folder and opens the filled-in form. A zip that could not be saved opens nothing.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ReportIssue } from "@/components/ReportIssue";
import { diagBundleList, diagBundleSave, isDemo, openExternal, reportPrefill, revealDiagBundle } from "@/lib/host";
import { HelpView } from "@/views/HelpView";

vi.mock("@/lib/host", async (original) => ({
  ...(await original<typeof import("@/lib/host")>()),
  isDemo: vi.fn(() => false),
  diagBundleList: vi.fn(),
  diagBundleSave: vi.fn(),
  revealDiagBundle: vi.fn(),
  openExternal: vi.fn(),
  reportPrefill: vi.fn(),
}));
vi.mock("@/lib/endpoints", () => ({
  api: {
    about: vi.fn(async () => Promise.reject(new Error("down"))),
    aboutReport: vi.fn(async () => Promise.reject(new Error("down"))),
    unknownDevices: vi.fn(async () => ({ devices: [], other: [] })),
    hardware: vi.fn(async () => ({ board: null, rows: [] })),
  },
}));

const observer = (globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver);

const report = { markdown: "", version: "1.2.3", windows: "Windows 11", hardware: "- board", other_rgb_apps: "none" };
const ONE_CLICK = "Save zip, open folder & report";
const DRAG = /The zip is not attached by itself\. Drag it into the report on GitHub\./;
const calls: string[] = [];

const scrolled = vi.fn();
beforeEach(() => {
  scrolled.mockClear();
  Element.prototype.scrollIntoView = scrolled;
  calls.length = 0;
  vi.mocked(isDemo).mockReturnValue(false);
  vi.mocked(diagBundleList).mockResolvedValue({ files: [{ name: "config/config.toml", bytes: 120 }], replaced: 0 });
  vi.mocked(diagBundleSave).mockImplementation(async () => {
    calls.push("save");
    return { path: "D:\\diag\\canvas-rgb-diag-1.zip", files: [], replaced: 3 };
  });
  vi.mocked(revealDiagBundle).mockImplementation(async () => void calls.push("reveal"));
  vi.mocked(openExternal).mockImplementation(async () => void calls.push("open"));
  vi.mocked(reportPrefill).mockResolvedValue({ version: "9.9.9", windows: "Windows 11", hardware: "- board", other_rgb_apps: "none" });
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const settle = () => act(async () => {});
const press = async (name: string) => {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
};

describe("Report issue", () => {
  it("always says to drag the zip in, also in the compact card", async () => {
    render(<ReportIssue report={report} compact />);
    await settle();
    expect(screen.getByText(DRAG)).toBeTruthy();
  });

  it("shows what is in the zip before anything is saved or opened", async () => {
    render(<ReportIssue report={report} compact />);
    expect(await screen.findByText("In the zip: 1 file, with personal details removed.")).toBeTruthy();
    expect(screen.queryByText("config/config.toml")).toBeNull();
    await press("Show files");
    expect(screen.getByText("config/config.toml")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hide files" }).getAttribute("aria-expanded")).toBe("true");
    expect(calls).toEqual([]);
  });

  it("saves the zip, opens its folder, then opens the filled-in form", async () => {
    render(<ReportIssue report={report} />);
    await settle();
    await press(ONE_CLICK);
    expect(calls).toEqual(["save", "reveal", "open"]);
    expect(vi.mocked(openExternal).mock.calls[0]![0]).toContain("version=1.2.3");
    expect(screen.getByRole("status").textContent).toContain("canvas-rgb-diag-1.zip");
    // The result takes the reminder's place. At the app's own window sizes nothing scrolls:
    // the key just pressed stays under the pointer.
    expect(screen.queryByText(DRAG)).toBeNull();
    expect(scrolled).not.toHaveBeenCalled();
  });

  it("brings the result into view in a window smaller than the app's smallest", async () => {
    vi.stubGlobal("innerHeight", 500);
    render(<ReportIssue report={report} />);
    await settle();
    await press(ONE_CLICK);
    expect(scrolled).toHaveBeenCalledWith({ block: "nearest" });
    vi.unstubAllGlobals();
    globalThis.ResizeObserver = observer;
  });

  it("opens no browser when the zip could not be saved, says why, and still reports without it", async () => {
    vi.mocked(diagBundleSave).mockRejectedValue("the disk is full");
    render(<ReportIssue report={report} />);
    await settle();
    await press(ONE_CLICK);
    expect(openExternal).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toContain("the disk is full");
    expect(screen.getByRole("alert").textContent).toContain("Press Open report to report without it.");
    expect(scrolled).toHaveBeenCalledWith({ block: "nearest" });
    await press("Open report");
    expect(openExternal).toHaveBeenCalledOnce();
  });

  it("still opens the form when only the folder would not open, and says where the zip is", async () => {
    vi.mocked(revealDiagBundle).mockRejectedValue("no");
    render(<ReportIssue report={report} />);
    await settle();
    await press(ONE_CLICK);
    expect(openExternal).toHaveBeenCalledOnce();
    expect(screen.getByRole("status").textContent).toContain("D:\\diag\\canvas-rgb-diag-1.zip");
    expect(scrolled).toHaveBeenCalledWith({ block: "nearest" });
  });

  it("offers no one-click key when the zip's files cannot be listed", async () => {
    vi.mocked(diagBundleList).mockRejectedValue("refused");
    render(<ReportIssue report={report} />);
    await settle();
    expect(screen.queryByRole("button", { name: ONE_CLICK })).toBeNull();
    expect(screen.getByRole("button", { name: "Open report" })).toBeTruthy();
  });

  it("says nothing about the address's length until something had to be shortened, then what", async () => {
    const { container } = render(<ReportIssue report={report} />);
    await settle();
    expect(container.textContent).not.toMatch(/characters|Shortened/);
    cleanup();
    render(<ReportIssue report={{ ...report, hardware: "board ".repeat(2000), other_rgb_apps: "app ".repeat(4000) }} />);
    await settle();
    expect(screen.getByText(/^Shortened to fit:/).textContent).toBe(
      "Shortened to fit: the hardware list (left out), the other RGB programs. Copy report has the full text.",
    );
  });

  it("calls the thing a person writes a report on every line", async () => {
    vi.mocked(openExternal).mockRejectedValue("no");
    const { container } = render(<ReportIssue report={null} />);
    await settle();
    await press("Open report");
    expect(container.textContent).not.toMatch(/issue/i);
    expect(scrolled).toHaveBeenCalledWith({ block: "nearest" });
  });

  it("has no zip key in a browser", async () => {
    vi.mocked(isDemo).mockReturnValue(true);
    render(<ReportIssue report={report} />);
    await settle();
    expect(screen.queryByRole("button", { name: ONE_CLICK })).toBeNull();
    expect(screen.getByText(DRAG)).toBeTruthy();
  });

  it("in Help fills the form from the tray while the background service is stopped", async () => {
    render(<HelpView />);
    await settle();
    await settle();
    expect(screen.getByLabelText("Report preview").textContent).toContain("version: 9.9.9");
    // Help's report shows its own zip line, and points at no list elsewhere on the page.
    expect(screen.getByText(/^In the zip:/)).toBeTruthy();
    expect(document.body.textContent).not.toContain("listed under");
  });
});
