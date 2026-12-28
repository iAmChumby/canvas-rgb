// "Fix a problem" (#1140): the person picks what is wrong and reads what the checks found.
// The sentences here are stand-ins: the real ones come from the checks and are only passed on.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TroubleshootPanel } from "@/components/TroubleshootPanel";
import { FixLink } from "@/components/FixLink";
import { RecoveryKeys } from "@/components/RecoveryKeys";
import { HelpView } from "@/views/HelpView";
import { diagCheck, isDemo, openExternal, reportPrefill } from "@/lib/host";
import { rescanForDevices } from "@/lib/store";
import type { CheckResult } from "@/proto/CheckResult";
import type { DiagReport } from "@/proto/DiagReport";

vi.mock("@/lib/host", async (original) => ({
  ...(await original<typeof import("@/lib/host")>()),
  isDemo: vi.fn(() => false),
  diagCheck: vi.fn(),
  openExternal: vi.fn(async () => undefined),
  reportPrefill: vi.fn(async () => ({ version: "1.0.0", windows: "Windows 11", hardware: "- board", other_rgb_apps: "none" })),
}));
vi.mock("@/lib/endpoints", () => ({
  api: {
    about: vi.fn(() => new Promise(() => {})),
    aboutReport: vi.fn(async () => Promise.reject(new Error("down"))),
    unknownDevices: vi.fn(async () => ({ devices: [], other: [] })),
    hardware: vi.fn(async () => ({ board: null, rows: [] })),
  },
}));
vi.mock("@/lib/store", async (original) => ({
  ...(await original<typeof import("@/lib/store")>()),
  rescanForDevices: vi.fn(async () => null),
}));

const check = (id: CheckResult["id"], verdict: CheckResult["verdict"], more: Partial<CheckResult> = {}): CheckResult => ({
  id,
  verdict,
  title: `Title ${id}`,
  summary: `Summary ${id}`,
  fixes: [],
  ...more,
});
const answer = (...checks: CheckResult[]): DiagReport => ({ problem: "other", checks });
const gives = (report: DiagReport) => vi.mocked(diagCheck).mockResolvedValue(report);
const pick = async (name: string) => {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
};
const headline = () => screen.getByRole("status").textContent;

beforeEach(() => vi.mocked(isDemo).mockReturnValue(false));
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const CHOICES: Array<[string, string]> = [
  ["canvas-rgb won't start or keeps stopping", "service_down"],
  ["My lights aren't working", "lights_not_working"],
  ["A device isn't showing up", "device_missing"],
  ["Fans aren't working", "fans_not_working"],
  ["Something else", "other"],
];

describe("Fix a problem", () => {
  it("offers five choices, checks nothing before a pick, and checks the one picked", async () => {
    gives(answer(check("service", "ok")));
    render(<TroubleshootPanel />);
    expect(diagCheck).not.toHaveBeenCalled();
    expect(headline()).toBe("");
    for (const [name, kind] of CHOICES) {
      await pick(name);
      expect(diagCheck).toHaveBeenLastCalledWith(kind);
      expect(screen.getByRole("button", { name }).getAttribute("aria-pressed")).toBe("true");
    }
  });

  it("says it is checking until the answer comes", async () => {
    let done: (r: DiagReport) => void = () => {};
    vi.mocked(diagCheck).mockReturnValue(new Promise((r) => (done = r)));
    render(<TroubleshootPanel />);
    await pick("Something else");
    expect(headline()).toContain("Checking");
    await act(async () => done(answer(check("service", "ok"))));
    expect(headline()).not.toContain("Checking");
  });

  it("counts the problems first and lists them above what is fine", async () => {
    gives(answer(check("service", "ok"), check("openrgb", "unknown"), check("pawnio", "found", { next: "Next step" }), check("saved_files", "found")));
    render(<TroubleshootPanel />);
    await pick("Something else");
    expect(headline()).toBe("2 problems found");
    const rows = within(screen.getByRole("list", { name: "What the checks found" })).getAllByRole("listitem");
    expect(rows.map((r) => within(r).getByRole("heading").textContent)).toEqual(["Title pawnio", "Title saved_files", "Title openrgb"]);
    expect(rows[0]!.textContent).toContain("Problem");
    expect(rows[0]!.textContent).toContain("Next step");
    expect(rows[2]!.textContent).toContain("Could not tell");
    expect(screen.getByText(/Fine:/).textContent).toContain("Title service");
  });

  it("says nothing is wrong, or that it could not tell, and leads to the report", async () => {
    gives(answer(check("service", "ok"), check("openrgb", "ok")));
    render(<TroubleshootPanel />);
    await pick("Something else");
    expect(headline()).toBe("Nothing wrong found");
    expect(screen.getByText(/Still not working\?/)).toBeTruthy();
    gives(answer(check("service", "unknown"), check("openrgb", "unknown")));
    await pick("My lights aren't working");
    expect(headline()).toBe("Could not tell what is wrong");
    gives(answer(check("service", "ok"), check("openrgb", "unknown")));
    await pick("Fans aren't working");
    expect(headline()).toBe("No problem found, but 1 check could not tell");
    expect(screen.getByRole("button", { name: "Report with these findings" })).toBeTruthy();
  });

  it("offers only fixes that need no administrator, and checks again after a rescan", async () => {
    gives(answer(check("device_missing", "found", { fixes: ["rescan_devices", "open_open_rgb_devices"] }), check("pawnio", "found", { fixes: ["open_pawn_io_page", "retry"] })));
    render(<TroubleshootPanel />);
    await pick("A device isn't showing up");
    expect(screen.queryByRole("button", { name: /restart|service/i })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Open the PawnIO download page" }));
    expect(openExternal).toHaveBeenLastCalledWith("https://github.com/namazso/PawnIO");
    fireEvent.click(screen.getByRole("button", { name: "OpenRGB's device list" }));
    expect(openExternal).toHaveBeenLastCalledWith("https://openrgb.org/devices.html");
    await pick("Rescan devices");
    expect(rescanForDevices).toHaveBeenCalledOnce();
    expect(diagCheck).toHaveBeenCalledTimes(2);
  });

  it("keeps the last pick's answer when an earlier one comes late", async () => {
    let late: (r: DiagReport) => void = () => {};
    vi.mocked(diagCheck).mockReturnValueOnce(new Promise((r) => (late = r)));
    render(<TroubleshootPanel />);
    await pick("Something else");
    gives(answer(check("openrgb", "ok")));
    await pick("My lights aren't working");
    await act(async () => late(answer(check("pawnio", "found"))));
    expect(headline()).toBe("Nothing wrong found");
  });

  it("puts what was found into the report, shown before anything opens", async () => {
    gives({ ...answer(check("pawnio", "found", { next: "Next step" })), problem: "fans_not_working" });
    const found = vi.fn();
    render(<TroubleshootPanel onFindings={found} />);
    await pick("Fans aren't working");
    await pick("Report with these findings");
    const preview = (await screen.findByLabelText("Report preview")).textContent;
    expect(preview).toContain("Picked: Fans aren't working");
    expect(preview).toContain("[Problem] Title pawnio: Summary pawnio");
    expect(preview).toContain("Next: Next step");
    expect(found).toHaveBeenLastCalledWith(expect.stringContaining("Summary pawnio"));
    expect(openExternal).not.toHaveBeenCalled();
  });

  it("says so, with a report still to hand, when the checks could not run", async () => {
    vi.mocked(diagCheck).mockRejectedValue(new Error("boom"));
    render(<TroubleshootPanel />);
    await pick("Something else");
    expect(screen.getByText("The checks could not run.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Report issue" })).toBeTruthy();
  });

  it("in a browser says where the checks run", () => {
    vi.mocked(isDemo).mockReturnValue(true);
    render(<TroubleshootPanel />);
    expect(screen.getByText(/Checks run in the tray app/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Something else" })).toBeNull();
    expect(screen.getByRole("button", { name: "Report issue" })).toBeTruthy();
  });

  it("is on the screen for a service that is not answering, and one press checks it", async () => {
    gives(answer(check("service", "found")));
    render(<RecoveryKeys title="canvas-rgb is not answering" problem="service_down" />);
    expect(diagCheck).not.toHaveBeenCalled();
    await pick("Fix a problem");
    expect(diagCheck).toHaveBeenCalledWith("service_down");
    expect(headline()).toBe("1 problem found");
    await pick("Report issue");
    expect((await screen.findByLabelText("Report preview")).textContent).toContain("Summary service");
  });

  it("a Fix a problem link opens Help with that problem already being checked", async () => {
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    gives(answer(check("pawnio", "found")));
    render(<FixLink problem="fans_not_working" />);
    fireEvent.click(screen.getByRole("link", { name: "Fix a problem" }));
    cleanup();
    await act(async () => {
      render(<HelpView />);
    });
    expect(diagCheck).toHaveBeenCalledExactlyOnceWith("fans_not_working");
  });

  it("drops a rescan's answer when the question has changed meanwhile", async () => {
    let rescanned: (v: null) => void = () => {};
    vi.mocked(rescanForDevices).mockReturnValueOnce(new Promise((r) => (rescanned = r)));
    gives(answer(check("device_missing", "found", { fixes: ["rescan_devices"] })));
    render(<TroubleshootPanel />);
    await pick("A device isn't showing up");
    await pick("Rescan devices");
    gives(answer(check("pawnio", "found")));
    await pick("Fans aren't working");
    await act(async () => rescanned(null));
    expect(vi.mocked(diagCheck).mock.calls.map((c) => c[0])).toEqual(["device_missing", "fans_not_working"]);
    expect(screen.getByRole("button", { name: "Fans aren't working" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("clears the old findings everywhere when checking again fails", async () => {
    gives(answer(check("pawnio", "found")));
    const found = vi.fn();
    render(<TroubleshootPanel onFindings={found} />);
    await pick("Fans aren't working");
    await pick("Report with these findings");
    vi.mocked(diagCheck).mockRejectedValue(new Error("boom"));
    await pick("Check again");
    expect(screen.getByText("The checks could not run.")).toBeTruthy();
    expect(found).toHaveBeenLastCalledWith(null);
    expect(screen.queryByLabelText(/Report.*preview/)).toBeNull();
  });

  it("does not open a report that was asked for under an earlier pick", async () => {
    let facts: (v: never) => void = () => {};
    vi.mocked(reportPrefill).mockReturnValueOnce(new Promise((r) => (facts = r)));
    gives(answer(check("pawnio", "found")));
    render(<TroubleshootPanel />);
    await pick("Fans aren't working");
    await pick("Report with these findings");
    await pick("Something else");
    await act(async () => facts({ version: "1", windows: "w", hardware: "h", other_rgb_apps: "o" } as never));
    expect(screen.queryByLabelText(/Report.*preview/)).toBeNull();
  });

  it("opens and closes the report with one key, and says which it is", async () => {
    gives(answer(check("pawnio", "found")));
    render(<TroubleshootPanel />);
    await pick("Fans aren't working");
    const key = screen.getByRole("button", { name: "Report with these findings" });
    await pick("Report with these findings");
    expect(key.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByLabelText(/Report.*preview/)).toBeTruthy();
    await pick("Report with these findings");
    expect(key.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByLabelText(/Report.*preview/)).toBeNull();
  });

  it("a banner's link pressed on Help checks there and then, and leaves nothing for later", async () => {
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    gives(answer(check("pawnio", "found")));
    let view = render(<HelpView />);
    render(<FixLink problem="fans_not_working" />);
    await act(async () => {
      fireEvent.click(screen.getByRole("link", { name: "Fix a problem" }));
    });
    expect(diagCheck).toHaveBeenCalledExactlyOnceWith("fans_not_working");
    expect(scrolled).toHaveBeenCalled();
    view.unmount();
    view = render(<HelpView />);
    await act(async () => {});
    expect(diagCheck).toHaveBeenCalledOnce();
  });

  it("checks again after a rescan when the same problem was pressed meanwhile", async () => {
    let rescanned: (v: null) => void = () => {};
    vi.mocked(rescanForDevices).mockReturnValueOnce(new Promise((r) => (rescanned = r)));
    gives(answer(check("device_missing", "found", { fixes: ["rescan_devices"] })));
    render(<TroubleshootPanel />);
    await pick("A device isn't showing up");
    await pick("Rescan devices");
    await pick("A device isn't showing up");
    await act(async () => rescanned(null));
    expect(vi.mocked(diagCheck).mock.calls).toHaveLength(3);
  });

  it("puts the keyboard on the picked problem when checking again fails", async () => {
    gives(answer(check("pawnio", "found")));
    render(<TroubleshootPanel />);
    await pick("Fans aren't working");
    vi.mocked(diagCheck).mockRejectedValue(new Error("boom"));
    screen.getByRole("button", { name: "Check again" }).focus();
    await pick("Check again");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fans aren't working" }));
  });
});
