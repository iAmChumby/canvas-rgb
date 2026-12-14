import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NameStackDialog } from "@/views/effects/StackOverlays";

// A Windows dialog's access keys (#723, AK-25): Save is Alt+S, Cancel is Alt+C, and the
// letters are underlined only while Alt is held.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(cleanup);

const mount = () =>
  render(
    <NameStackDialog
      nameDraft="Sunset"
      namingError={null}
      onChange={vi.fn()}
      onEnter={vi.fn()}
      onEscape={vi.fn()}
      onCancel={vi.fn()}
    />,
  );

describe("the name dialog's access keys (#723)", () => {
  it("binds Save to Alt+S and Cancel to Alt+C", () => {
    mount();
    expect(screen.getByRole("button", { name: "Save" }).getAttribute("data-access-key")).toBe("s");
    expect(screen.getByRole("button", { name: "Cancel" }).getAttribute("data-access-key")).toBe("c");
  });

  it("underlines the letters only while Alt is held", () => {
    const { container } = mount();
    const dialog = screen.getByRole("dialog");
    expect(dialog.getAttribute("data-alt")).toBe("false");
    expect(container.querySelectorAll("u")).toHaveLength(0);

    fireEvent.keyDown(window, { key: "Alt" });
    expect(dialog.getAttribute("data-alt")).toBe("true");
    expect([...container.querySelectorAll("u")].map((letter) => letter.textContent)).toEqual(["S", "C"]);

    fireEvent.keyUp(window, { key: "Alt" });
    expect(dialog.getAttribute("data-alt")).toBe("false");
    expect(container.querySelectorAll("u")).toHaveLength(0);
  });

  it("clears the underlines when the window loses focus", () => {
    const { container } = mount();
    fireEvent.keyDown(window, { key: "Alt" });
    expect(container.querySelectorAll("u")).toHaveLength(2);
    act(() => {
      window.dispatchEvent(new Event("blur"));
    });
    expect(container.querySelectorAll("u")).toHaveLength(0);
  });
});
