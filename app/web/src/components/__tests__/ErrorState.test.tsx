import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ErrorState } from "@/components/ErrorState";
import { ApiFailure, caught, inContext, messageOf, presetFailure } from "@/lib/errors";

afterEach(cleanup);

const refusal = new ApiFailure(500, "internal", "the daemon said no", undefined, "Try again in a moment.");

describe("the error anatomy takes the caught value (#576, F8/F9)", () => {
  it("puts a view's title over the error's own words and the daemon's next step", () => {
    render(<ErrorState message="The list may be old." error={refusal} />);
    const card = screen.getByRole("alert");
    expect([...card.querySelectorAll("p")].map((p) => p.textContent)).toEqual([
      "The list may be old.",
      "Try again in a moment.",
      "the daemon said no",
    ]);
  });

  it("never says the title twice", () => {
    render(<ErrorState message="the daemon said no" error={new Error("the daemon said no")} />);
    expect(screen.getAllByText("the daemon said no")).toHaveLength(1);
  });

  it("says the context in front of the words in the compact form", () => {
    render(<ErrorState compact context="Rescan failed:" error="no reply" />);
    expect(screen.getByRole("alert").textContent).toBe("Rescan failed: no reply");
  });

  it("keeps an empty line, with nothing invented, when a reserved row has no error", () => {
    render(<ErrorState compact context="Rescan failed:" error={null} />);
    expect(screen.getByRole("alert").textContent).toBe("");
  });

  it("carries its own retry as a key in the compact form", () => {
    const onRetry = vi.fn();
    render(<ErrorState compact error="no reply" onRetry={onRetry} />);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("repeats a cut line in the tooltip", () => {
    render(<ErrorState compact tooltip error={refusal} />);
    expect(screen.getByRole("alert").getAttribute("data-tip")).toBe("the daemon said no");
  });

  it("says the next step after the words of a compact line that has no key row (K2)", () => {
    render(<ErrorState compact tooltip error="unknown header" next="Press the key again to retry." />);
    const line = screen.getByRole("alert");
    expect(line.textContent).toBe("unknown header. Press the key again to retry.");
    expect(line.getAttribute("data-tip")).toBe("unknown header. Press the key again to retry.");
    expect(screen.getByText("unknown header")).toBeTruthy();
  });

  it("says the error's own hint over the view's next step", () => {
    render(<ErrorState compact error={refusal} next="Set it again." />);
    expect(screen.getByRole("alert").textContent).toBe("the daemon said no. Try again in a moment.");
  });

  it("says no next step on an empty reserved line", () => {
    render(<ErrorState compact error={null} next="Set it again." />);
    expect(screen.getByRole("alert").textContent).toBe("");
  });

  it("links the Details key to the panel it opens (#932 A-062)", () => {
    render(<ErrorState compact error={refusal} details />);
    const key = screen.getByRole("button", { name: "Details" });
    expect(key.getAttribute("aria-expanded")).toBe("false");
    const controls = key.getAttribute("aria-controls");
    expect(controls).toBeTruthy();

    fireEvent.click(key);
    expect(key.getAttribute("aria-expanded")).toBe("true");
    // The id the key names is the revealed card's own id.
    expect(document.getElementById(controls!)?.getAttribute("data-anatomy")).toBe("error-state");
  });

  it("keeps the logs key's name outside the tray and says why it is disabled", () => {
    render(<ErrorState error={refusal} />);
    const logs = screen.getByRole("button", { name: "Open logs folder" }) as HTMLButtonElement;
    expect(logs.disabled).toBe(true);
    expect(logs.getAttribute("data-tip")).toBe("Tray app only");
    expect(screen.getByText("Tray app only")).toBeTruthy();
  });
});

describe("what a view stores (#576, F8/F9)", () => {
  it("keeps the caught error and its hint", () => {
    expect(caught(refusal)).toBe(refusal);
    expect(messageOf(caught(42))).toBe("unknown error");
  });

  it("keeps the hint when context is added", () => {
    const said = inContext("Saved, but it did not start:", refusal);
    expect(messageOf(said)).toBe("Saved, but it did not start: the daemon said no");
    expect((said as ApiFailure).hint).toBe("Try again in a moment.");
  });

  it("words a preset failure as the strip did", () => {
    expect(messageOf(presetFailure(new Error("Couldn't save the preset. The file could not be written. Close any program that has canvas-rgb's files open, then try again. If it keeps failing, restart canvas-rgb."), "save"))).toBe(
      "Not saved: The file could not be written. Close any program that has canvas-rgb's files open, then try again. If it keeps failing, restart canvas-rgb.",
    );
    const clash = new ApiFailure(409, "conflict", "that name is taken");
    expect(presetFailure(clash, "save")).toBe(clash);
  });
});

describe("the raw error behind a sentence (#794)", () => {
  const raw = "could not write displays.json: Access is denied. (os error 5)";
  const failed = new ApiFailure(500, "internal", "Couldn't save the preset.", undefined, undefined, { details: raw });
  const copied = async (error: unknown) => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<ErrorState error={error} version="1.0" />);
    fireEvent.click(screen.getByRole("button", { name: "Copy error" }));
    await vi.waitFor(() => expect(writeText).toHaveBeenCalled());
    return writeText.mock.calls[0]![0] as string;
  };

  it("is on the clipboard and not on the card", async () => {
    expect(await copied(failed)).toBe(`Couldn't save the preset.\n${raw}\n1.0`);
    expect(screen.queryByText(raw)).toBeNull();
  });

  it("adds nothing when the daemon sent none", async () => {
    expect(await copied(new ApiFailure(500, "internal", "Couldn't save.", undefined, undefined, {}))).toBe(
      "Couldn't save.\n1.0",
    );
  });

  it("stays with the error when a view rewords it", async () => {
    expect(await copied(presetFailure(failed, "save"))).toContain(raw);
    cleanup();
    expect(await copied(inContext("Saved, but it did not start:", failed))).toContain(raw);
  });
});
