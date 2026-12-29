// The app's own screens for a crash and an unknown address (#886).

import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import PageError from "@/app/error";
import NotFound from "@/app/not-found";

const push = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ push }), usePathname: () => "/" }));

afterEach(cleanup);

describe("crash and unknown-address screens (#886)", () => {
  it("says what happened, what still works and offers Reload, Copy error and Report issue", () => {
    render(<PageError error={new Error("boom")} />);
    expect(screen.getByText("This page stopped working.")).toBeTruthy();
    expect(screen.getByText(/lights and fans are not stopped/)).toBeTruthy();
    const detail = screen.getByText("boom");
    const disclosure = detail.closest("details");
    expect(disclosure).toBeTruthy();
    expect(disclosure?.open).toBe(false);
    expect(screen.getByText("Technical details")).toBeTruthy();
    for (const name of ["Reload", "Copy error", "Report issue"]) {
      expect(screen.getByRole("button", { name })).toBeTruthy();
    }
  });

  it("opens the report without the tray, with our title and not the thrown words", async () => {
    render(<PageError error={new Error("C:\\secret\\boom")} />);
    fireEvent.click(screen.getByRole("button", { name: "Report issue" }));
    const preview = await screen.findByLabelText("Report preview");
    expect(preview.textContent).toContain("This page stopped working.");
    expect(preview.textContent).not.toContain("secret");
  });

  it("survives a thrown value that is not an Error", () => {
    render(<PageError error={null as unknown as Error} />);
    expect(screen.getByText("This page stopped working.")).toBeTruthy();
  });

  it("sends an unknown address to Scenes", () => {
    render(<NotFound />);
    fireEvent.click(screen.getByRole("button", { name: "Go to Scenes" }));
    expect(push).toHaveBeenCalledWith("/");
  });
});
