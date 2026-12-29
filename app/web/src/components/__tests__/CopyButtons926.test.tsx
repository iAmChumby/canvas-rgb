import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ErrorState } from "@/components/ErrorState";
import { RecoveryKeys } from "@/components/RecoveryKeys";
import { api } from "@/lib/endpoints";
import { patchSnap } from "@/lib/store";
import { StandingNotices } from "@/shell/GlobalBanners";
import type { AboutReport } from "@/proto/AboutReport";
import type { Status } from "@/proto/Status";

// #926: copy buttons share one success/refusal rule, and Copy details writes in the press itself.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/help/",
}));

afterEach(() => {
  cleanup();
  patchSnap({ status: null });
  vi.restoreAllMocks();
});

function setClipboard(writeText: ReturnType<typeof vi.fn>) {
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
}

function downStatus(): Status {
  return {
    version: "0.24.0",
    power: "running",
    brightness: 100,
    fps_target: 30,
    fps_measured: 30,
    frame_time_ms: 33.3,
    frames_rendered: 0,
    parked: false,
    devices_connected: 1,
    devices_total: 1,
    preview_subscribers: 0,
    active_effects: [],
    openrgb: "connected",
    service: "down",
    service_down_ms: 14_000,
    conflicts: [],
    show_zone_panel: false,
    onboarding_complete: true,
    faults: [],
    active_scene: { id: "main", name: "Main" },
  } as unknown as Status;
}

describe("Copy details on the fan warning", () => {
  const details = {
    markdown: "full report",
    version: "0.24.0",
    windows: "Windows 11 Home 10.0.26300",
    hardware: "not collected",
    other_rgb_apps: "not collected",
  } as AboutReport;

  it("fetches the details once when the keys appear and copies the Windows version in the press (A-059)", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    setClipboard(writeText);
    const about = vi.spyOn(api, "aboutReport").mockResolvedValue(details);
    patchSnap({ status: downStatus() });
    render(<StandingNotices />);
    await waitFor(() => expect(about).toHaveBeenCalledTimes(1));
    await act(async () => {
      await Promise.resolve();
    });
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    // The write starts in the click handler itself, not after another await.
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(about).toHaveBeenCalledTimes(1);
    const text = String(writeText.mock.calls[0]?.[0]);
    expect(text).toContain("Windows: Windows 11 Home 10.0.26300");
    expect(text).not.toContain("unknown");
    expect(await screen.findByRole("button", { name: "Copied details" })).toBeTruthy();
  });

  it("keeps a failed details fetch silent and copies unknown in the press (A-059)", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    setClipboard(writeText);
    const about = vi.spyOn(api, "aboutReport").mockRejectedValue(new Error("the daemon is down"));
    patchSnap({ status: downStatus() });
    render(<StandingNotices />);
    await waitFor(() => expect(about).toHaveBeenCalledTimes(1));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByText(/the daemon is down/i)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    const text = String(writeText.mock.calls[0]?.[0]);
    expect(text).toContain("Windows: unknown");
    expect(await screen.findByRole("button", { name: "Copied details" })).toBeTruthy();
  });

  it("copies unknown in the press while the details request has not answered (timeout)", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    setClipboard(writeText);
    const about = vi.spyOn(api, "aboutReport").mockReturnValue(new Promise<AboutReport>(() => {}));
    patchSnap({ status: downStatus() });
    render(<StandingNotices />);
    await waitFor(() => expect(about).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    const text = String(writeText.mock.calls[0]?.[0]);
    expect(text).toContain("Windows: unknown");
    expect(await screen.findByRole("button", { name: "Copied details" })).toBeTruthy();
  });

  it("keeps the report key's own fetch and refusal after the silent banner fetch fails (A-059)", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    setClipboard(writeText);
    const about = vi
      .spyOn(api, "aboutReport")
      .mockRejectedValueOnce(new Error("the banner fetch failed"))
      .mockRejectedValueOnce(new Error("the report key failed"));
    patchSnap({ status: downStatus() });
    render(<StandingNotices />);
    await waitFor(() => expect(about).toHaveBeenCalledTimes(1));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByText(/the banner fetch failed/i)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Report issue" }));
    await waitFor(() => expect(about).toHaveBeenCalledTimes(2));
    expect(await screen.findByText("The report key failed")).toBeTruthy();
  });

  it("returns to Copy details when a later copy is refused (A-270, A-059)", async () => {
    const writeText = vi
      .fn()
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error("clipboard refused"));
    setClipboard(writeText);
    const about = vi.spyOn(api, "aboutReport").mockResolvedValue(details);
    patchSnap({ status: downStatus() });
    render(<StandingNotices />);
    await waitFor(() => expect(about).toHaveBeenCalledTimes(1));
    await act(async () => {
      await Promise.resolve();
    });
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    await screen.findByRole("button", { name: "Copied details" });
    fireEvent.click(screen.getByRole("button", { name: "Copied details" }));
    await screen.findByRole("button", { name: "Copy details" });
    expect(screen.getByText("The clipboard refused the copy.")).toBeTruthy();
  });
});

describe("RecoveryKeys Copy details", () => {
  it("does not claim Copied while the clipboard never answers (timeout)", async () => {
    const writeText = vi.fn(() => new Promise<void>(() => {}));
    setClipboard(writeText);
    render(<RecoveryKeys title="Canvas RGB" detail="The fan service stopped" version="0.24.0" />);
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByRole("button", { name: "Copy details" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Copied details" })).toBeNull();
    expect(screen.queryByText("The clipboard refused the copy.")).toBeNull();
  });

  it("returns to Copy details when a later copy is refused (A-270)", async () => {
    const writeText = vi
      .fn()
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error("clipboard refused"));
    setClipboard(writeText);
    render(<RecoveryKeys title="Canvas RGB" detail="The fan service stopped" version="0.24.0" />);
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    await screen.findByRole("button", { name: "Copied details" });
    fireEvent.click(screen.getByRole("button", { name: "Copied details" }));
    await screen.findByRole("button", { name: "Copy details" });
    expect(screen.getByText("The clipboard refused the copy.")).toBeTruthy();
  });
});

describe("ErrorState Copy error", () => {
  it("returns to Copy error when a later copy is refused (sibling of A-270)", async () => {
    const writeText = vi
      .fn()
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error("clipboard refused"));
    setClipboard(writeText);
    render(<ErrorState error={new Error("the daemon is down")} version="0.24.0" />);
    fireEvent.click(screen.getByRole("button", { name: "Copy error" }));
    await screen.findByRole("button", { name: "Copied" });
    fireEvent.click(screen.getByRole("button", { name: "Copied" }));
    await screen.findByRole("button", { name: "Copy error" });
    expect(screen.getByText("The clipboard refused the copy.")).toBeTruthy();
  });
});
