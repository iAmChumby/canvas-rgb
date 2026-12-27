import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "@/lib/errors";
import { NewEffectChooser } from "@/views/effects/NewEffectChooser";
import { STARTER_EFFECTS } from "@/views/effects/blankEffect";

afterEach(cleanup);

describe("a failed read from New from code > Copy (#794)", () => {
  it("offers Details, whose card has Copy error with the raw error", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const failure = new ApiFailure(500, "internal", "The file for Gale could not be read.", undefined, undefined, {
      details: "Gale.html: (os error 32)",
    });
    render(
      <NewEffectChooser effects={[]} busy={null} error={failure}
        onTemplate={() => {}} onBlank={() => {}} onCopy={() => {}} onCancel={() => {}} />,
    );
    expect(screen.queryByText(/os error/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Details" }));
    // Readable, and outside the live alert: opening the card announces nothing raw.
    expect(screen.getByText("Gale.html: (os error 32)")).toBeTruthy();
    for (const alert of screen.getAllByRole("alert")) expect(alert.textContent).not.toContain("os error");
    fireEvent.click(screen.getByRole("button", { name: "Copy error" }));
    await vi.waitFor(() => expect(writeText).toHaveBeenCalled());
    expect(writeText.mock.calls[0]![0]).toContain("Gale.html: (os error 32)");
  });
});

describe("starter templates in New effect (#1161)", () => {
  it("lists all four templates with their plain summaries and reports the chosen one", () => {
    const onTemplate = vi.fn();
    render(
      <NewEffectChooser effects={[]} busy={null} error={null}
        onTemplate={onTemplate} onBlank={() => {}} onCopy={() => {}} onCancel={() => {}} />,
    );
    expect(screen.getByText("Start from a template")).toBeTruthy();
    for (const [title, summary] of [
      ["Gradient", "Moving two-color blend"],
      ["Particles", "Drifting glowing sparks"],
      ["Fire", "Rising ember columns"],
      ["Sound-reactive", "Bars that follow PC audio; glows softly when silent"],
    ] as const) {
      expect(screen.getByRole("button", { name: new RegExp(title) })).toBeTruthy();
      expect(screen.getByText(summary)).toBeTruthy();
    }
    fireEvent.click(screen.getByRole("button", { name: /Particles/ }));
    expect(onTemplate).toHaveBeenCalledTimes(1);
    expect(onTemplate).toHaveBeenCalledWith(STARTER_EFFECTS.find((t) => t.key === "particles"));
  });
});
