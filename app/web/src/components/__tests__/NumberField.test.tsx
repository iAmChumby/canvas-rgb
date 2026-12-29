import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NumberField } from "@/components/NumberField";

// A number entry's keys. Escape is the field's own, as it is FigureField's and NameField's
// (#408 review, finding 1): the draft goes back to the value, nothing is committed, and the key
// stops at the field so an overlay or a panel around it does not take Escape as its own.

beforeAll(() => {
  // The field's stepper reads the reduced-motion query, which jsdom does not have.
  window.matchMedia ??= ((query: string) =>
    ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList);
});

afterEach(cleanup);

function setup(over: Partial<React.ComponentProps<typeof NumberField>> = {}) {
  const onCommit = vi.fn();
  render(<NumberField label="Devices on JARGB 1" min={1} max={300} value={3} onCommit={onCommit} {...over} />);
  return onCommit;
}

const field = () => screen.getByRole("textbox", { name: "Devices on JARGB 1" }) as HTMLInputElement;

describe("NumberField", () => {
  it("puts the value back on Escape and commits nothing", () => {
    const onCommit = setup();
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "7" } });
    expect(input.value).toBe("7");

    fireEvent.keyDown(input, { key: "Escape" });

    expect(input.value).toBe("3");
    expect(onCommit).not.toHaveBeenCalled();

    // The value Escape put back is the one a blur after it commits: nothing, because the draft is
    // gone and the value has not changed.
    fireEvent.blur(input);
    expect(onCommit).not.toHaveBeenCalled();
  });

  it("holds its out-of-range line in a wrapper a property row can let span its whole row", () => {
    const onCommit = vi.fn();
    render(<NumberField label="Speed value" min={0} max={100} value={40} onCommit={onCommit} />);
    const input = screen.getByRole("textbox", { name: "Speed value" });
    fireEvent.change(input, { target: { value: "letters" } });
    const line = screen.getByText("Speed value takes a number from 0 to 100.");
    const wrap = line.closest(".num-field-wrap");
    expect(wrap).toBeTruthy();
    expect(wrap?.parentElement?.getAttribute("style")).toBeNull();
  });

  it("stops Escape at the field, so a listener above it never sees the key", () => {
    const above = vi.fn();
    window.addEventListener("keydown", above);
    try {
      const onCommit = setup();
      const input = field();
      fireEvent.focus(input);
      fireEvent.change(input, { target: { value: "7" } });

      fireEvent.keyDown(input, { key: "Escape" });

      expect(above).not.toHaveBeenCalled();
      expect(onCommit).not.toHaveBeenCalled();
      expect(input.value).toBe("3");
    } finally {
      window.removeEventListener("keydown", above);
    }
  });

  it("cancels on a blank draft: clearing the box never commits the minimum (#931)", () => {
    const onCommit = setup({ min: 10, max: 100, value: 30 });
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "" } });
    fireEvent.blur(input);
    expect(onCommit).not.toHaveBeenCalled();
    expect(input.value).toBe("30");

    input.focus();
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onCommit).not.toHaveBeenCalled();
    expect(input.value).toBe("30");
  });

  it("still steps with the arrow keys, and a draft is never what a step commits", () => {
    const onCommit = setup();
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "7" } });

    fireEvent.keyDown(input, { key: "ArrowUp" });

    // The arrow commits the value it stepped, not the text that was left over from a bad entry.
    expect(onCommit).toHaveBeenCalledWith(4);
  });

  it("keeps a number its owner refused in the field, still editable and marked invalid", () => {
    const onCommit = vi.fn(() => false as const);
    render(<NumberField label="Devices on JARGB 1" min={1} max={300} value={3} onCommit={onCommit} />);
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "40" } });
    fireEvent.blur(input);

    // The step refused 40: the text stays so a stray digit can be fixed, not retyped (CT-60).
    expect(onCommit).toHaveBeenCalledWith(40);
    expect(input.value).toBe("40");
    expect(input.getAttribute("aria-invalid")).toBe("true");

    // Typing again takes the refusal mark off.
    fireEvent.change(input, { target: { value: "4" } });
    expect(input.value).toBe("4");
    expect(input.getAttribute("aria-invalid")).toBe("false");
  });

  it("says the valid range for a number outside it, instead of only a red border", () => {
    const onCommit = setup();
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "999" } });

    // The range stands under the field while the draft is out of it.
    expect(screen.getByText("Devices on JARGB 1 takes a number from 1 to 300.")).toBeTruthy();
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(input.getAttribute("aria-describedby")).toBeTruthy();

    // Back in range the sentence goes; Escape would put the value back.
    fireEvent.change(input, { target: { value: "30" } });
    expect(screen.queryByText("Devices on JARGB 1 takes a number from 1 to 300.")).toBeNull();
    fireEvent.blur(input);
    expect(onCommit).toHaveBeenCalledWith(30);
  });

  it("still holds an out-of-range commit at the cap, as its callers settle on", () => {
    const onCommit = setup();
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "999" } });
    fireEvent.blur(input);
    expect(onCommit).toHaveBeenCalledWith(300);
  });

  it("clears the draft when its owner takes the number", () => {
    const onCommit = vi.fn(() => true);
    render(<NumberField label="Devices on JARGB 1" min={1} max={300} value={3} onCommit={onCommit} />);
    const input = field();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "7" } });
    fireEvent.blur(input);

    expect(onCommit).toHaveBeenCalledWith(7);
    expect(input.value).toBe("3");
  });
});
