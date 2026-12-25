import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Checkbox } from "@/components/Checkbox";
import { Chip } from "@/components/Chip";
import { Segmented } from "@/components/Segmented";
import { StatePage } from "@/components/StatePage";

// #930/#932: focus is never dropped by disabling the focused control, a radio group always
// has one tab stop, a blocked unticked box reads unticked, and a countdown is not a live region.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
});

afterEach(cleanup);

describe("Chip pending (#930 A-067, A-233)", () => {
  it("stays enabled and focused while pending, and refuses presses without disabling", () => {
    const onClick = vi.fn();
    const onPointerDown = vi.fn();
    const view = render(
      <Chip label="Scene A" onClick={onClick} onPointerDown={onPointerDown}>
        Scene A
      </Chip>,
    );
    const chip = screen.getByRole("button", { name: "Scene A" }) as HTMLButtonElement;
    act(() => chip.focus());
    expect(document.activeElement).toBe(chip);

    view.rerender(
      <Chip label="Scene A" pending onClick={onClick} onPointerDown={onPointerDown}>
        Scene A
      </Chip>,
    );

    // A disabled button cannot hold focus, so pending must not disable: the press is refused
    // through aria-disabled and the guarded handlers instead.
    expect(chip.disabled).toBe(false);
    expect(chip.getAttribute("aria-disabled")).toBe("true");
    expect(chip.getAttribute("aria-busy")).toBe("true");
    expect(document.activeElement).toBe(chip);

    fireEvent.click(chip);
    fireEvent.pointerDown(chip);
    expect(onClick).not.toHaveBeenCalled();
    expect(onPointerDown).not.toHaveBeenCalled();

    // Once the save settles, the chip presses again.
    view.rerender(
      <Chip label="Scene A" onClick={onClick} onPointerDown={onPointerDown}>
        Scene A
      </Chip>,
    );
    fireEvent.click(chip);
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("a pending chip still hears its keys: Ctrl+Arrow reorder is not a press (#993 review)", () => {
    const onKeyDown = vi.fn();
    const view = render(
      <Chip label="Scene A" pending onClick={vi.fn()} onKeyDown={onKeyDown}>
        Scene A
      </Chip>,
    );
    const chip = screen.getByRole("button", { name: "Scene A" }) as HTMLButtonElement;
    act(() => chip.focus());
    fireEvent.keyDown(chip, { key: "ArrowRight", ctrlKey: true });
    // The reorder key reaches its handler while pending; only activation is refused.
    expect(onKeyDown).toHaveBeenCalledTimes(1);
    view.unmount();
  });

  it("a genuinely disabled chip stays disabled", () => {
    render(
      <Chip label="Scene B" disabled onClick={vi.fn()}>
        Scene B
      </Chip>,
    );
    expect((screen.getByRole("button", { name: "Scene B" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("Segmented tab stop (#930 A-073)", () => {
  const options = [
    { value: "strip", label: "Line" },
    { value: "ring", label: "Ring" },
  ];

  it("has one tabbable choice even when the value matches no option", () => {
    const onChange = vi.fn();
    render(<Segmented label="Shape" value="grid" options={options} onChange={onChange} />);
    const radios = screen.getAllByRole("radio");
    expect(radios.map((r) => r.getAttribute("tabindex"))).toEqual(["0", "-1"]);

    // The keyboard can enter and move: ArrowRight picks the next choice and focus follows.
    act(() => (radios[0] as HTMLElement).focus());
    fireEvent.keyDown(radios[0]!, { key: "ArrowRight" });
    expect(onChange).toHaveBeenCalledWith("ring");
  });

  it("has one tabbable choice even when the checked choice is disabled", () => {
    render(
      <Segmented
        label="Shape"
        value="strip"
        options={[{ value: "strip", label: "Line", disabled: true }, { value: "ring", label: "Ring" }]}
        onChange={vi.fn()}
      />,
    );
    const radios = screen.getAllByRole("radio");
    expect(radios.map((r) => r.getAttribute("tabindex"))).toEqual(["-1", "0"]);
  });

  it("with a disabled checked choice, arrows start from the focused choice (#993 review)", () => {
    const onChange = vi.fn();
    render(
      <Segmented
        label="Shape"
        value="strip"
        options={[
          { value: "strip", label: "Line", disabled: true },
          { value: "ring", label: "Ring" },
          { value: "grid", label: "Grid" },
        ]}
        onChange={onChange}
      />,
    );
    const radios = screen.getAllByRole("radio");
    act(() => (radios[1] as HTMLElement).focus());
    fireEvent.keyDown(radios[1]!, { key: "ArrowRight" });
    expect(onChange).toHaveBeenCalledWith("grid");
  });

  it("keeps the checked choice as the tab stop in the ordinary case", () => {
    render(<Segmented label="Shape" value="ring" options={options} onChange={vi.fn()} />);
    expect(screen.getAllByRole("radio").map((r) => r.getAttribute("tabindex"))).toEqual(["-1", "0"]);
  });

  it("has no tab stop when every choice is disabled", () => {
    render(
      <Segmented
        label="Shape"
        value="strip"
        options={options.map((o) => ({ ...o, disabled: true }))}
        onChange={vi.fn()}
      />,
    );
    expect(screen.getAllByRole("radio").map((r) => r.getAttribute("tabindex"))).toEqual(["-1", "-1"]);
  });
});

describe("Checkbox glyphs (#932 A-068)", () => {
  const glyph = (container: HTMLElement) => container.querySelector(".tick-box")?.querySelector("svg");

  it("a blocked unticked box shows an empty box, matching aria-checked false", () => {
    const { container } = render(<Checkbox label="Row" checked={false} blocked onToggle={vi.fn()} />);
    const box = screen.getByRole("checkbox", { name: "Row" });
    expect(box.getAttribute("aria-checked")).toBe("false");
    expect(glyph(container)).toBeNull();
  });

  it("a partly ticked column still shows the minus, and a ticked blocked box shows its tick", () => {
    const mixed = render(<Checkbox label="All" checked={false} mixed onToggle={vi.fn()} />);
    expect(screen.getByRole("checkbox", { name: "All" }).getAttribute("aria-checked")).toBe("mixed");
    expect(glyph(mixed.container)).not.toBeNull();
    cleanup();
    const ticked = render(<Checkbox label="Row" checked blocked onToggle={vi.fn()} />);
    expect(glyph(ticked.container)).not.toBeNull();
  });
});

describe("StatePage countdown (#932 A-074)", () => {
  it("shows the tried/next line without a live region announcing it every second", () => {
    const { container } = render(
      <StatePage
        icon={null}
        title="Not answering"
        lead="The daemon is not answering."
        keeps={["Settings you already saved"]}
        lastTryAt={Date.now() - 3000}
        nextTryInMs={8000}
        onRetry={async () => undefined}
      />,
    );
    const detail = container.querySelector(".state-page-detail");
    expect(detail?.textContent).toContain("tried 3 s ago");
    expect(detail?.getAttribute("aria-live")).toBeNull();
  });
});
