// Credits page (#578): the generated notices are grouped by licence, carry a
// count, and keep the long licence texts behind one disclosure per licence.

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openExternal } from "@/lib/host";
import { CreditsView } from "@/views/CreditsView";

const { push } = vi.hoisted(() => ({ push: vi.fn() }));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push }),
  usePathname: () => "/credits/",
}));

vi.mock("@/lib/host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/host")>()),
  openExternal: vi.fn(async () => undefined),
}));

const DATA = {
  thanks: [{ name: "OpenRGB", url: "https://codeberg.org/OpenRGB/OpenRGB", body: "Talks to the hardware." }],
  foundations: [{ name: "Tauri", url: "https://v2.tauri.app/", body: "Hosts the editor." }],
  groups: [
    {
      licence: "MIT",
      count: 2,
      packages: [
        { name: "react", version: "19.3.1", source: "npm" },
        { name: "ts-rs", version: "12.0.1", source: "rust" },
      ],
      texts: ["MIT TEST TEXT"],
    },
    {
      licence: "APL-PLACEHOLDER",
      count: 1,
      packages: [{ name: "next", version: "16.4.6", source: "npm" }],
      texts: ["APACHE TEST TEXT"],
    },
  ],
  counts: { rustCrates: 1, npmPackages: 2, licences: 2, notices: 3 },
};

beforeEach(() => {
  push.mockClear();
  vi.mocked(openExternal).mockClear();
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => ({ ok: true, json: async () => DATA })),
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the Credits page", () => {
  it("reads the generated asset once and shows the credited people and the stack", async () => {
    render(<CreditsView />);
    await waitFor(() => expect(screen.getByText("Talks to the hardware.")).toBeTruthy());
    expect(screen.getByText("Hosts the editor.")).toBeTruthy();
    expect(screen.getAllByRole("link", { name: /OpenRGB/ }).length).toBe(1);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch).toHaveBeenCalledWith("/notices/credits.json");
  });

  it("opens a credited website through the host, never through the editor's router", async () => {
    render(<CreditsView />);
    const link = await screen.findByRole("link", { name: /OpenRGB/ });
    expect(link.getAttribute("href")).toBe("https://codeberg.org/OpenRGB/OpenRGB");
    fireEvent.click(link);
    expect(openExternal).toHaveBeenCalledWith("https://codeberg.org/OpenRGB/OpenRGB");
    expect(push).not.toHaveBeenCalled();
  });

  it("words a failed credits read for a person and retries it", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    render(<CreditsView />);
    expect(await screen.findByText("The credits and licenses could not be loaded.")).toBeTruthy();
    expect(
      screen.getByText("Try again, or check the installed files and report the issue if it keeps happening."),
    ).toBeTruthy();
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, json: async () => DATA })));
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.getByText("Talks to the hardware.")).toBeTruthy());
  });

  it("explains a missing credits file without showing raw HTTP status codes", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 404 })));
    render(<CreditsView />);
    expect(await screen.findByText("The credits file is missing from this build.")).toBeTruthy();
    expect(screen.queryByText(/404/)).toBeNull();
    expect(screen.queryByText(/answered/i)).toBeNull();
    expect(screen.getByText(/docs\/thanks\.md/)).toBeTruthy();
  });

  it("does not show raw HTTP status codes for other non-OK responses", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 500 })));
    render(<CreditsView />);
    expect(await screen.findByText("The credits and licenses could not be loaded.")).toBeTruthy();
    expect(screen.queryByText(/500/)).toBeNull();
    expect(screen.queryByText(/answered/i)).toBeNull();
  });

  it("says so when the browser refuses to open a credit link", async () => {
    vi.mocked(openExternal).mockRejectedValueOnce(new Error("no browser"));
    render(<CreditsView />);
    const link = await screen.findByRole("link", { name: /OpenRGB/ });
    fireEvent.click(link);
    expect(await screen.findByText("The link could not be opened in your browser.")).toBeTruthy();
  });

  it("groups the notices by licence with a count and each package's name, version and source", async () => {
    render(<CreditsView />);
    await waitFor(() => expect(screen.getByText("MIT")).toBeTruthy());
    expect(screen.getByText("2 packages")).toBeTruthy();
    expect(screen.getByText("1 package")).toBeTruthy();
    expect(screen.getByText("react")).toBeTruthy();
    expect(screen.getByText("19.3.1")).toBeTruthy();
    expect(screen.getAllByText("npm").length).toBe(2);
    expect(screen.getByText("rust")).toBeTruthy();
    expect(screen.getByText("3 packages · 2 licenses")).toBeTruthy();
  });

  it("opens one licence's disclosure to show the full text, leaving the other closed", async () => {
    render(<CreditsView />);
    await waitFor(() => expect(screen.getByText("MIT")).toBeTruthy());
    const summary = screen.getByText("Read the MIT text (2 notices)");
    const details = summary.closest("details");
    expect(details?.open).toBe(false);
    fireEvent.click(summary);
    expect(details?.open).toBe(true);
    expect(screen.getByText("MIT TEST TEXT")).toBeTruthy();
    const other = screen.getByText("Read the APL-PLACEHOLDER text (1 notice)").closest("details");
    // jsdom does not apply the browser's `details:not([open])` hiding, so the
    // state is asserted on the element, not on visual text visibility.
    expect(other?.open).toBe(false);
  });
});
