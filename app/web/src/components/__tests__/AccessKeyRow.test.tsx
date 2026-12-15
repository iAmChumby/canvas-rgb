import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AccessKeyRow, KeyLabel } from "@/components/AccessKeyRow";
import { Button } from "@/components/Button";

// An inline prompt (Replace / Cancel) answers Alt+letter like a dialog does (#723, AK-25).
function Prompt({ onReplace, onCancel }: { onReplace: () => void; onCancel: () => void }) {
  return (
    <AccessKeyRow>
      <input aria-label="Name" />
      <Button data-access-key="r" aria-keyshortcuts="Alt+R" onClick={onReplace}>
        <KeyLabel text="Replace" letter="r" />
      </Button>
      <Button data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onCancel}>
        <KeyLabel text="Cancel" letter="c" />
      </Button>
    </AccessKeyRow>
  );
}

describe("AccessKeyRow", () => {
  afterEach(() => {
    cleanup();
    fireEvent.keyUp(window, { key: "Alt" });
  });

  it("presses the key its letter marks, and underlines the letter only while Alt is held", () => {
    const onReplace = vi.fn();
    const onCancel = vi.fn();
    const { container } = render(<Prompt onReplace={onReplace} onCancel={onCancel} />);
    expect(container.querySelector("u")).toBeNull();
    fireEvent.keyDown(window, { key: "Alt", altKey: true });
    expect([...container.querySelectorAll("u")].map((u) => u.textContent)).toEqual(["R", "C"]);
    fireEvent.keyDown(window, { key: "r", altKey: true });
    expect(onReplace).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(window, { key: "c", altKey: true });
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("leaves Alt+letter typed in a field to the field", () => {
    const onReplace = vi.fn();
    render(<Prompt onReplace={onReplace} onCancel={() => undefined} />);
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Name" }), { key: "r", altKey: true });
    expect(onReplace).not.toHaveBeenCalled();
  });
  it("gives a shared letter to the newest surface only, so one press never acts twice", () => {
    const older = vi.fn();
    const newer = vi.fn();
    const { rerender } = render(
      <>
        <AccessKeyRow>
          <Button data-access-key="c" onClick={older}>
            Cancel
          </Button>
        </AccessKeyRow>
      </>,
    );
    rerender(
      <>
        <AccessKeyRow>
          <Button data-access-key="c" onClick={older}>
            Cancel
          </Button>
        </AccessKeyRow>
        <AccessKeyRow>
          <Button data-access-key="c" onClick={newer}>
            Cancel
          </Button>
        </AccessKeyRow>
      </>,
    );
    fireEvent.keyDown(window, { key: "c", altKey: true });
    expect(newer).toHaveBeenCalledTimes(1);
    expect(older).not.toHaveBeenCalled();
    // When the newer surface goes, the letter is the older one's again.
    rerender(
      <>
        <AccessKeyRow>
          <Button data-access-key="c" onClick={older}>
            Cancel
          </Button>
        </AccessKeyRow>
      </>,
    );
    fireEvent.keyDown(window, { key: "c", altKey: true });
    expect(older).toHaveBeenCalledTimes(1);
    expect(newer).toHaveBeenCalledTimes(1);
  });
});
