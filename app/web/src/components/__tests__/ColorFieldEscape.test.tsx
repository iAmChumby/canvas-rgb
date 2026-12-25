// Issue #719: Escape in the colour picker must back out, not save.
//
// The defect: `ColorField.close` always ran `onCommit`, even when the popover was closed by
// Escape, so the Boot colour setting saved the half-picked colour with no undo. The rule
// (ER54): a layer dismissed with Escape must not commit a change disguised as a dismissal.
//
// Asserted on what a person sees and what the caller is told: after Escape the hex shown is
// the colour the picker opened with, `onCommit` is not called, and the caller's value is put
// back. Clicking outside still commits the picked colour, as before.
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { ColorField } from "@/components/ColorField";
import { notify } from "@/components/Notify";

vi.mock("@/components/Notify", () => ({ notify: vi.fn() }));

const OPEN = "#ff0000";
const PICKED = "#00ff00";

beforeAll(() => {
  if (!("PointerEvent" in window)) {
    class PE extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
  Element.prototype.setPointerCapture = () => {};
  Element.prototype.releasePointerCapture = () => {};
  Element.prototype.hasPointerCapture = () => false;
  window.matchMedia ??= ((query: string) =>
    ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList);
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView = () => {};
});

afterEach(() => {
  cleanup();
  document.documentElement.removeAttribute("data-motion");
});

/** The field as a caller holds it: the colour on screen, and the commit it is handed. */
function Host({ onCommit }: { onCommit: (hex: string) => void }) {
  const [value, setValue] = useState(OPEN);
  return (
    <>
      <ColorField
        label="Boot colour"
        value={value}
        swatches={[{ hex: PICKED, label: "Ink" }]}
        onChange={setValue}
        onCommit={onCommit}
      />
      <output data-testid="held">{value}</output>
    </>
  );
}

/** The same field with nothing set yet (#745): the caller's value starts unset. */
function HostNone({ onCommit }: { onCommit: (hex: string) => void }) {
  const [value, setValue] = useState("");
  return (
    <>
      <ColorField
        label="Boot colour"
        value={value}
        noneLabel="None"
        swatches={[{ hex: PICKED, label: "Ink" }]}
        onChange={setValue}
        onCommit={onCommit}
      />
      <output data-testid="held">{value}</output>
    </>
  );
}

/** The hex the field shows beside its swatch. */
const shown = (container: HTMLElement) => container.querySelector(".color-hex")?.textContent;
/** The colour the caller holds after every live change. */
const held = (container: HTMLElement) => container.querySelector('[data-testid="held"]')?.textContent;

function openAndPick(container: HTMLElement) {
  fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
  fireEvent.click(document.querySelector(".picker-swatch") as HTMLButtonElement);
}

describe("#719: Escape in the colour picker backs out", () => {
  it("Escape restores the colour the picker opened with and commits nothing", () => {
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    openAndPick(container);
    expect(shown(container), "the pick is live while the picker is open").toBe(PICKED);

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(onCommit, "Escape commits nothing").not.toHaveBeenCalled();
    expect(shown(container), "the swatch shows the colour it opened with").toBe(OPEN);
    expect(held(container), "the caller holds the colour it opened with").toBe(OPEN);
  });

  it("Escape with a hex typed but not entered still shows and holds the old colour", () => {
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    const field = document.querySelector(".picker-hex") as HTMLInputElement;
    field.focus();
    fireEvent.change(field, { target: { value: PICKED } });

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(onCommit, "Escape commits nothing").not.toHaveBeenCalled();
    expect(shown(container), "the typed hex is dropped with the picker").toBe(OPEN);
    expect(held(container), "the caller holds the colour it opened with").toBe(OPEN);
  });

  it("a drag value still waiting for its frame is dropped by Escape", async () => {
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    // A held arrow on the hue strip is a stream: its value waits for the next frame.
    fireEvent.keyDown(document.querySelector(".picker-hue") as HTMLElement, { key: "ArrowRight", shiftKey: true });

    fireEvent.keyDown(document.body, { key: "Escape" });
    await new Promise((done) => setTimeout(done, 60));

    expect(onCommit, "Escape commits nothing").not.toHaveBeenCalled();
    expect(held(container), "the queued value never reaches the caller").toBe(OPEN);
    expect(shown(container)).toBe(OPEN);
  });

  it("a hex typed but not entered is committed by a click outside", () => {
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    const field = document.querySelector(".picker-hex") as HTMLInputElement;
    field.focus();
    fireEvent.change(field, { target: { value: PICKED } });

    fireEvent.pointerDown(document.body);

    expect(onCommit).toHaveBeenLastCalledWith(PICKED);
    expect(held(container), "what the caller holds is what was committed").toBe(PICKED);
  });

  it("with nothing set, Escape after a pick goes back to None and commits nothing (#745 follow-up)", () => {
    const onCommit = vi.fn();
    const { container } = render(<HostNone onCommit={onCommit} />);
    expect(shown(container), "an unset field shows its none word, not black").toBe("None");
    openAndPick(container);
    expect(shown(container)).toBe(PICKED);

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(onCommit, "Escape commits nothing").not.toHaveBeenCalled();
    expect(shown(container), "the field goes back to None, not the black fallback").toBe("None");
    expect(held(container), "the caller holds no colour again").toBe("");
  });

  it("with nothing set, reopening after that Escape and closing untouched still commits nothing", () => {
    const onCommit = vi.fn();
    const { container } = render(<HostNone onCommit={onCommit} />);
    openAndPick(container);
    fireEvent.keyDown(document.body, { key: "Escape" });

    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    fireEvent.pointerDown(document.body);

    expect(onCommit, "a later untouched close saves no fallback colour").not.toHaveBeenCalled();
    expect(shown(container)).toBe("None");
    expect(held(container)).toBe("");
  });

  it("with nothing set, a pick of the black the picker opened on is still backed out by Escape", () => {
    const onCommit = vi.fn();
    const { container } = render(<HostNone onCommit={onCommit} />);
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    const hex = document.querySelector(".picker-hex") as HTMLInputElement;
    fireEvent.change(hex, { target: { value: "#000000" } });
    fireEvent.keyDown(hex, { key: "Enter" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    // Reopen and close untouched: nothing was chosen, so nothing is saved.
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    fireEvent.pointerDown(document.body);
    expect(onCommit, "black that was picked and backed out is never saved").not.toHaveBeenCalled();
    expect(shown(container)).toBe("None");
  });

  it("a short code left by a click outside is refused out loud in a notice, and the old color stays (#992 review)", () => {
    vi.mocked(notify).mockClear();
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    const field = document.querySelector(".picker-hex") as HTMLInputElement;
    field.focus();
    fireEvent.change(field, { target: { value: "#FF" } });

    fireEvent.pointerDown(document.body);

    expect(notify).toHaveBeenCalledWith("#FF is not a full color code. The color is still #ff0000.", "warn");
    expect(held(container), "the caller still holds the old color").toBe(OPEN);
    expect(shown(container), "the field still shows the old color").toBe(OPEN);
  });

  it("Escape with a short code stays silent: no notice, nothing committed (#992 review)", () => {
    vi.mocked(notify).mockClear();
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    fireEvent.click(container.querySelector(".color-swatch") as HTMLButtonElement);
    const field = document.querySelector(".picker-hex") as HTMLInputElement;
    field.focus();
    fireEvent.change(field, { target: { value: "#FF" } });

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(notify).not.toHaveBeenCalled();
    expect(onCommit).not.toHaveBeenCalled();
    expect(held(container)).toBe(OPEN);
  });

  it("a click outside still commits the colour that was picked", () => {
    const onCommit = vi.fn();
    const { container } = render(<Host onCommit={onCommit} />);
    openAndPick(container);

    fireEvent.pointerDown(document.body);

    expect(onCommit).toHaveBeenCalledWith(PICKED);
    expect(held(container)).toBe(PICKED);
  });
});
