// A popover that holds a dialog's action keys answers Alt+letter like the dialog does (#796,
// AK-25), and the same press while typing in a field inside it does not fire: the field keeps
// the keypress, as every text field in the app does.

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Popover } from "@/components/Popover";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
});

afterEach(cleanup);

function Host({ onSave, onCancel }: { onSave: () => void; onCancel: () => void }) {
  const anchor = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={anchor} type="button">
        Open
      </button>
      <Popover anchor={anchor} open onClose={vi.fn()} label="Details">
        <input aria-label="Preset name" />
        <button type="button" data-access-key="s" aria-keyshortcuts="Alt+S" onClick={onSave}>
          Save
        </button>
        <button type="button" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onCancel}>
          Cancel
        </button>
      </Popover>
    </>
  );
}

describe("a popover holding dialog action keys (#796)", () => {
  it("Alt+S and Alt+C press the same keys a click presses", () => {
    const onSave = vi.fn();
    const onCancel = vi.fn();
    render(<Host onSave={onSave} onCancel={onCancel} />);
    fireEvent.keyDown(window, { key: "s", altKey: true });
    fireEvent.keyDown(window, { key: "c", altKey: true });
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("Alt+S inside the popover's text field does not fire Save", () => {
    const onSave = vi.fn();
    render(<Host onSave={onSave} onCancel={vi.fn()} />);
    fireEvent.keyDown(screen.getByLabelText("Preset name"), { key: "s", altKey: true });
    expect(onSave).not.toHaveBeenCalled();
  });
});
