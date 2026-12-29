import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FoundHardware } from "@/components/FoundHardware";
import { api } from "@/lib/endpoints";
import type { HardwareReport } from "@/proto/HardwareReport";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined, prefetch: () => undefined }),
}));

vi.mock("@/lib/endpoints", () => ({
  api: {
    hardware: vi.fn(),
  },
}));

const sampleReport: HardwareReport = {
  board: "MAG X870 TOMAHAWK WIFI (MS-7E51)",
  rows: [
    {
      kind: "lights",
      name: "ARGB Case Strip",
      state: "works",
      can: "36 LEDs controlled.",
    },
    {
      kind: "fans",
      name: "MAG X870 TOMAHAWK WIFI (MS-7E51)",
      state: "read_only",
      can: "Speeds shown. Run the fan test to control them.",
    },
    {
      kind: "temperatures",
      name: "Temperatures",
      state: "partly",
      can: "GPU shown.",
      cannot: "CPU temperature is not readable.",
    },
    {
      kind: "controller",
      name: "8BitDo Ultimate 2 Wireless",
      state: "not_controlled",
      can: "Connected over Bluetooth.",
      cannot: "Settings need the 2.4G receiver or a cable.",
    },
    {
      kind: "display",
      name: "Pump display",
      state: "unknown",
      can: "Not connected right now.",
    },
  ],
};

beforeEach(() => {
  vi.mocked(api.hardware).mockReset();
});

afterEach(() => {
  cleanup();
});

describe("FoundHardware (#1186)", () => {
  it("shows a loading state until the report arrives", async () => {
    let resolveFn: (value: HardwareReport) => void = () => {};
    vi.mocked(api.hardware).mockReturnValueOnce(
      new Promise<HardwareReport>((resolve) => {
        resolveFn = resolve;
      }),
    );

    render(<FoundHardware />);
    expect(screen.getByTestId("found-hardware-loading")).toBeTruthy();

    await act(async () => {
      resolveFn(sampleReport);
    });

    expect(screen.queryByTestId("found-hardware-loading")).toBeNull();
    expect(screen.getByText("ARGB Case Strip")).toBeTruthy();
  });

  it("renders every state label, the board name, and the last-line device request", async () => {
    const onRequestDevice = vi.fn();
    vi.mocked(api.hardware).mockResolvedValueOnce(sampleReport);

    render(<FoundHardware embedded onRequestDevice={onRequestDevice} />);

    expect(screen.getByText("What canvas-rgb found")).toBeTruthy();
    expect(await screen.findAllByTestId("found-hardware-row")).toHaveLength(5);
    expect(screen.getByText("Works")).toBeTruthy();
    expect(screen.getByText("Read only")).toBeTruthy();
    expect(screen.getByText("Partly")).toBeTruthy();
    expect(screen.getByText("Not controlled")).toBeTruthy();
    expect(screen.getByText("Not known")).toBeTruthy();
    expect(screen.getByText("Speeds shown. Run the fan test to control them.")).toBeTruthy();
    expect(
      screen.getByText("Connected over Bluetooth. Settings need the 2.4G receiver or a cable."),
    ).toBeTruthy();
    expect(screen.getByText("Something missing?")).toBeTruthy();

    const btn = screen.getByRole("button", { name: "Send a device request." });
    expect(btn.className).toContain("btn");
    fireEvent.click(btn);
    expect(onRequestDevice).toHaveBeenCalledOnce();
  });

  it("shows an error and retries when there is no answer", async () => {
    vi.mocked(api.hardware)
      .mockRejectedValueOnce(new Error("no answer"))
      .mockResolvedValueOnce(sampleReport);

    render(<FoundHardware />);

    expect(await screen.findByText("What canvas-rgb found could not be read.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Try again/i }));

    await waitFor(() => expect(screen.getByText("ARGB Case Strip")).toBeTruthy());
  });

  it("shows a very long device name whole, with no tooltip needed to read it", async () => {
    const longName = "Super Ultra Modular Wireless Mechanical Gaming Keyboard With Side Diffusers And Programmable OLED Screen Edition 2026".repeat(2);
    vi.mocked(api.hardware).mockResolvedValueOnce({
      board: null,
      rows: [
        {
          kind: "keyboard",
          name: longName,
          state: "works",
          can: "104 LEDs controlled.",
        },
      ],
    });

    render(<FoundHardware />);
    const nameEl = await screen.findByText(longName);
    expect(nameEl.hasAttribute("data-tip")).toBe(false);
    const css = readFileSync(join(process.cwd(), "src/components/FoundHardware.module.css"), "utf8");
    for (const part of [".name", ".board"]) {
      const body = css.slice(css.indexOf(`${part} {`), css.indexOf("}", css.indexOf(`${part} {`)));
      expect(body).not.toMatch(/ellipsis|nowrap/);
    }
    const summaryEl = screen.getByText("104 LEDs controlled.");
    expect(summaryEl.hasAttribute("data-tip-cut")).toBe(false);
  });

  it("renders a more-below cue that turns on when rows overflow the scroll pane", async () => {
    vi.mocked(api.hardware).mockResolvedValueOnce(sampleReport);
    render(<FoundHardware />);
    await screen.findAllByTestId("found-hardware-row");
    const cue = screen.getByText("More below ↓");
    const scroll = cue.previousElementSibling as HTMLElement;
    Object.defineProperty(scroll, "scrollHeight", { configurable: true, value: 600 });
    Object.defineProperty(scroll, "clientHeight", { configurable: true, value: 280 });
    Object.defineProperty(scroll, "scrollTop", { configurable: true, value: 0 });
    act(() => void scroll.dispatchEvent(new Event("scroll")));
    expect(scroll.dataset.more).toBe("true");
  });
});
