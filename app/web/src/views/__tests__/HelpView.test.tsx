import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openExternal } from "@/lib/host";
import { ApiFailure } from "@/lib/errors";
import { NAV } from "@/shell/Rail";
import { HelpView } from "@/views/HelpView";
import { patchSnap } from "@/lib/store";
import type { About } from "@/proto/About";
import type { Status } from "@/proto/Status";
import type { AboutReport } from "@/proto/AboutReport";
import type { UpdateState } from "@/proto/UpdateState";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const about: About = {
  version: "0.20.0",
  commit: "abc1234",
  build_date: "2026-11-26",
  os: "Windows 11 Home 10.0.26300",
  service_version: "0.9.1",
  last_exit: "unknown",
};

const report: AboutReport = {
  markdown: "# canvas-rgb support report\n\n- canvas-rgb: 0.20.0\n- Windows: Windows 11\n",
  version: "0.20.0",
  windows: "Windows 11 Home 10.0.26300",
  hardware: "- Desk pad | Maker | LED strip | hid | 1d57:fa60",
  other_rgb_apps: "not checked",
};

const writeText = vi.fn(async (text: string) => {
  expect(typeof text).toBe("string");
});

const { api } = vi.hoisted(() => ({
  api: { about: vi.fn(), aboutReport: vi.fn(), setSafeStart: vi.fn(), unknownDevices: vi.fn(async () => ({ devices: [], other: [] })), hardware: vi.fn(async () => ({ board: null, rows: [] })) },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/help/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children, className, prefetch: _prefetch, ...rest }: {
    href: string; children?: React.ReactNode; className?: string; prefetch?: boolean;
  }) => {
    void _prefetch;
    return <a href={href} className={className} {...rest}>{children}</a>;
  },
}));

vi.mock("@/lib/host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/host")>()),
  isDemo: () => false,
  openExternal: vi.fn(async () => undefined),
}));

function update(): UpdateState {
  return {
    current_version: "0.20.0",
    auto_check: true,
    last_check: null,
    phase: { kind: "idle" },
    available: null,
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    previous: null,
    went_back_to: null,
    go_back_error: null,
  };
}

beforeEach(() => {
  writeText.mockClear();
  vi.mocked(openExternal).mockClear();
  api.about.mockReset().mockResolvedValue(about);
  api.aboutReport.mockReset().mockResolvedValue(report);
  api.setSafeStart.mockReset().mockResolvedValue({ mode: "safe", restarting: true });
  patchSnap({ update: null, status: null });
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText },
    configurable: true,
  });
});

afterEach(() => {
  cleanup();
});

describe("the Help & About page", () => {
  it("copies the exact string it displays, even when the status changes before the click", async () => {
    render(<HelpView />);
    const receipt = await screen.findByTestId("receipt-text");
    await waitFor(() => expect(receipt.textContent).toBe(report.markdown));

    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(report.markdown));
    expect(writeText.mock.calls[0]?.[0]).toBe(receipt.textContent);

    await act(async () => {
      patchSnap({ update: update() });
    });
    fireEvent.click(screen.getByRole("button", { name: "Copied" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(2));
    expect(writeText.mock.calls[1]?.[0]).toBe(writeText.mock.calls[0]?.[0]);
    expect(writeText.mock.calls[1]?.[0]).toBe(receipt.textContent);
  });

  it("returns to Copy when a later copy is refused (sibling of A-270)", async () => {
    writeText.mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("clipboard refused"));
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await screen.findByRole("button", { name: "Copied" });
    fireEvent.click(screen.getByRole("button", { name: "Copied" }));
    await screen.findByRole("button", { name: "Copy" });
    expect(screen.getByText(/The report could not be copied/)).toBeTruthy();
  });

  it("says unknown or gives a reason for every value the daemon did not send", async () => {
    api.about.mockResolvedValueOnce({
      version: "0.20.0",
      commit: null,
      build_date: null,
      os: null,
      service_version: null,
      last_exit: "unknown",
    });
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    // Version is always sent; the other identity rows say "unknown" or name why (U12).
    await waitFor(() => expect(screen.getAllByText("unknown").length).toBe(4));
  });

  it("is a navigation door at every width", () => {
    const help = NAV.find((item) => item.href === "/help/");
    expect(help?.label).toBe("Help and About");
  });

  it("wraps every Go-to address and keeps the full URL in its name", async () => {
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    const keys = Array.from(document.querySelectorAll(".help-key"));
    expect(keys).toHaveLength(5);
    const rows = [
      { address: "iamchumby.github.io/canvas-rgb/guides", tip: "https://iamchumby.github.io/canvas-rgb/guides/" },
      { address: "iamchumby.github.io/canvas-rgb/docs", tip: "https://iamchumby.github.io/canvas-rgb/docs/" },
      { address: "github.com/iAmChumby/canvas-rgb", tip: "https://github.com/iAmChumby/canvas-rgb" },
      { address: "…/docs/privacy.md", tip: "https://github.com/iAmChumby/canvas-rgb/blob/main/docs/privacy.md" },
      { address: "Projects and licenses", tip: "/credits/" },
    ];
    for (const [i, key] of keys.entries()) {
      const address = key.querySelector(".help-key-address");
      expect(address?.textContent).toBe(rows[i]!.address);
      expect(address?.querySelectorAll("wbr")).toHaveLength(rows[i]!.address.split("/").length - 1);
      expect(address?.getAttribute("data-tip")).toBe(rows[i]!.tip);
      expect(key.querySelector(".help-key-hint")).toBeNull();
    }
    const cssPath = ["src/styles/app.css", "app/web/src/styles/app.css"]
      .map((p) => resolve(process.cwd(), p))
      .find((p) => existsSync(p));
    expect(cssPath).toBeDefined();
    const css = readFileSync(cssPath!, "utf8");
    const keyRule = css.match(/\.help-key\s*\{[^}]*\}/)?.[0] ?? "";
    expect(keyRule).toMatch(/height:\s*auto/);
    expect(keyRule).toMatch(/white-space:\s*normal/);
    expect(keyRule).not.toMatch(/border-radius:\s*0/);
    const addressRule = css.match(/\.help-key-address\s*\{[^}]*\}/)?.[0] ?? "";
    expect(addressRule).toMatch(/white-space:\s*normal/);
    expect(addressRule).toMatch(/word-break:\s*keep-all/);
    expect(addressRule).toMatch(/overflow-wrap:\s*normal/);
    expect(addressRule).not.toMatch(/overflow-wrap:\s*anywhere/);
    expect(addressRule).not.toMatch(/text-overflow:\s*ellipsis/);
  });

  it("keeps release notes in the identity panel and opens Credits in the app", async () => {
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    const keys = Array.from(document.querySelectorAll(".help-key"));
    const externalKeys = keys.filter((k) => k.getAttribute("href")?.startsWith("https://"));
    expect(externalKeys).toHaveLength(4);
    for (const key of keys) {
      expect(key.textContent).not.toContain("Release notes");
    }
    for (const key of externalKeys) {
      expect(key.querySelector(".help-key-arrow")).not.toBeNull();
    }
    const credits = screen.getByRole("link", { name: "Credits: Projects and licenses" });
    expect(credits.getAttribute("href")).toBe("/credits/");
    expect(credits.querySelector(".help-key-arrow")).toBeNull();
    fireEvent.click(credits);
    expect(openExternal).not.toHaveBeenCalled();
    const notes = screen.getByRole("link", { name: "Release notes for this version" });
    expect(notes.getAttribute("href")).toBe("/updates/");
  });

  it("opens external keys through the host control layer", async () => {
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    fireEvent.click(screen.getByRole("link", { name: /^Developer docs/ }));
    await waitFor(() =>
      expect(openExternal).toHaveBeenCalledWith("https://iamchumby.github.io/canvas-rgb/docs/"),
    );
  });

  it("leads to the plain user guides, beside the developer docs (#1132)", async () => {
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    const guides = screen.getByRole("link", { name: /^User guides/ });
    expect(guides.getAttribute("href")).toBe("https://iamchumby.github.io/canvas-rgb/guides/");
    fireEvent.click(guides);
    await waitFor(() =>
      expect(openExternal).toHaveBeenCalledWith("https://iamchumby.github.io/canvas-rgb/guides/"),
    );
  });

  it("puts Copy in the report header beside the character count", async () => {
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    const copy = screen.getByRole("button", { name: "Copy" });
    const head = copy.closest(".panel-head");
    expect(head).not.toBeNull();
    expect(head?.querySelector(".help-count")).not.toBeNull();
    expect(head?.querySelector(".receipt")).toBeNull();
    const notes = screen.getByRole("link", { name: "Release notes for this version" });
    expect(notes.className).toContain("btn");
    // An in-app route wears no external-link arrow (UN6).
    expect(notes.querySelector("svg")).toBeNull();
  });

  it("shows plain words for the last run", async () => {
    api.about.mockResolvedValueOnce({ ...about, last_exit: "clean" });
    render(<HelpView />);
    await screen.findByText("ended normally");
    cleanup();
    api.about.mockResolvedValueOnce({ ...about, last_exit: "unclean" });
    render(<HelpView />);
    await screen.findByText("closed unexpectedly");
  });

  it("keeps the restart key busy until the mode changes, not just the request", async () => {
    patchSnap({ status: { safe_start: { active: false } } as Status });
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /safe start/i }));
    });
    const key = screen.getByRole("button", { name: /safe start/i });
    expect(key.getAttribute("aria-busy")).toBe("true");
    expect(screen.getByText("Restarting in safe start…")).toBeTruthy();
  });

  it("ends the restart wait for good once the mode has changed", async () => {
    patchSnap({ status: { safe_start: { active: false } } as Status });
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /safe start/i }));
    });
    // The status shows the new mode: the wait is over.
    await act(async () => {
      patchSnap({ status: { safe_start: { active: true } } as Status });
    });
    expect(screen.getByRole("button", { name: "Restart canvas-rgb normally" }).getAttribute("aria-busy")).toBeNull();
    // The mode going back later, with no press, is not a restart this page asked for.
    await act(async () => {
      patchSnap({ status: { safe_start: { active: false } } as Status });
    });
    expect(screen.getByRole("button", { name: /safe start/i }).getAttribute("aria-busy")).toBeNull();
    expect(screen.queryByText("Restarting in safe start…")).toBeNull();
  });

  it("keeps a failed safe-start request in plain words, never the route", async () => {
    api.setSafeStart.mockRejectedValueOnce(new ApiFailure(404, "no_route", "no route PUT /api/v1/safe-start"));
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /safe start/i }));
    });
    expect(screen.getByText("Safe start could not be started.")).toBeTruthy();
    expect(screen.queryByText(/PUT \/api\/v1/)).toBeNull();
  });

  it("drops the header skeleton once the report has failed", async () => {
    api.about.mockRejectedValueOnce(new Error("down"));
    api.aboutReport.mockRejectedValueOnce(new Error("down"));
    render(<HelpView />);
    await screen.findByText("Identity and the system report could not be read.");
    const head = document.querySelector(".help-report-head");
    expect(head?.querySelector(".help-count")).toBeNull();
    expect(head?.querySelector(".inline-skel")).toBeNull();
  });

  it("names the real read error instead of blaming canvas-rgb when it is connected", async () => {
    patchSnap({ status: { safe_start: { active: false } } as Status });
    api.about.mockRejectedValueOnce(new Error("the request was refused"));
    api.aboutReport.mockRejectedValueOnce(new Error("the request was refused"));
    render(<HelpView />);
    await screen.findByText("Identity and the system report could not be read.");
    expect(screen.getAllByText("the request was refused").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Try again, or copy the error for a report.").length).toBeGreaterThan(0);
    expect(screen.queryByText("Check that canvas-rgb is running, then try again.")).toBeNull();
  });

  it("calls the local program one thing: the service", async () => {
    api.about.mockResolvedValueOnce({ ...about, service_version: null });
    render(<HelpView />);
    await screen.findByText("not collected: the service has not answered");
    expect(screen.queryByText(/fan service/)).toBeNull();
  });

  it("replaces skeletons with an error and a Try again key when the fetch fails", async () => {
    api.about.mockRejectedValueOnce(new Error("down"));
    api.aboutReport.mockRejectedValueOnce(new Error("down"));
    render(<HelpView />);
    expect(await screen.findByText("Identity and the system report could not be read.")).toBeTruthy();
    expect(screen.queryByTestId("receipt-text")).toBeNull();
    expect(screen.queryAllByText("unknown")).toHaveLength(0);
    await act(async () => {
      fireEvent.click(screen.getAllByRole("button", { name: /Try again/i })[0]!);
    });
    await waitFor(() =>
      expect(screen.getByTestId("receipt-text").textContent).toBe(report.markdown),
    );
  });

  it("shows the full copyable AI agent prompt with every ask-first item from AGENTS.md", async () => {
    render(<HelpView />);
    const promptEl = await screen.findByTestId("agent-prompt");
    const details = promptEl.closest("details");
    expect(details).not.toBeNull();
    expect(details?.hasAttribute("open")).toBe(false);
    expect(screen.getByText("Copy this into your AI agent. It says what the agent may do and what needs your yes.")).toBeTruthy();
    expect(screen.getByText("Show the text")).toBeTruthy();
    const prompt = promptEl.textContent ?? "";

    expect(prompt).toContain("canvas-rgb --help");
    expect(prompt).toContain("canvas-rgb status");
    expect(prompt).toContain("skills\\");
    expect(prompt).toContain("Never read the api-token file");
    expect(prompt).toContain("Never post, comment, or open an issue on GitHub without my OK");
    expect(prompt).not.toMatch(/C:\\Program Files/i);
    expect(prompt).not.toMatch(/\bdaemon\b/i);

    const agentsPath = ["AGENTS.md", "../../AGENTS.md"]
      .map((p) => resolve(process.cwd(), p))
      .find((p) => existsSync(p));
    expect(agentsPath).toBeDefined();
    const agents = readFileSync(agentsPath!, "utf8").replace(/\r\n/g, "\n");
    const starts = [
      "- These change the person",
      "These show on the lights at once",
      "- Fans cool the PC",
      "- `quit`, `safe-start`",
    ];
    const needed: string[] = [
      "devices list --rescan",
      "peripherals show --fresh",
      "audio test start --listen",
      "diag fail-sensor",
      "fans test",
      "--force",
    ];
    for (const start of starts) {
      const idx = agents.indexOf(start);
      expect(idx, `missing section ${start} in AGENTS.md`).toBeGreaterThanOrEqual(0);
      const rest = agents.slice(idx);
      const end = rest.search(/\n- |\n\n/);
      const block = (end >= 0 ? rest.slice(0, end) : rest).split("Do not run")[0]!;
      const matches = [...block.matchAll(/`([a-z][a-z -]*)`/g)].map((m) => m[1]!);
      expect(matches.length).toBeGreaterThan(0);
      needed.push(...matches);
    }
    const missing = [...new Set(needed)].filter((cmd) => !prompt.includes(`\`${cmd}`));
    expect(missing).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: "Copy prompt" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(prompt));
    await screen.findByRole("button", { name: "Copied" });
  });

  it("reports a refused clipboard copy for the AI agent prompt and opens the text without touching the report button", async () => {
    writeText.mockRejectedValueOnce(new Error("clipboard refused"));
    render(<HelpView />);
    const promptEl = await screen.findByTestId("agent-prompt");
    expect(promptEl.closest("details")?.hasAttribute("open")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Copy prompt" }));
    await screen.findByText(/The prompt could not be copied: the clipboard refused it/);
    expect(promptEl.closest("details")?.hasAttribute("open")).toBe(true);
    expect(screen.getByRole("button", { name: "Copy prompt" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copy" })).toBeTruthy();
  });
});
