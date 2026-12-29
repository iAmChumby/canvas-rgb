import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipLayer, cutFocus } from "@/components/AppTooltip";

afterEach(cleanup);

function page(node: React.ReactNode) {
  const view = render(
    <>
      {node}
      <TooltipLayer />
    </>,
  );
  const bubble = () => document.querySelector<HTMLElement>(".tip-layer")!;
  const shown = () => (bubble().dataset.shown === "true" ? bubble().textContent : null);
  return { ...view, shown };
}
const hover = (el: Element) => fireEvent.pointerOver(el, { pointerType: "mouse" });
/** A box whose text is wider than it: cut with an ellipsis. */
function widths(el: Element, scroll: number, client: number) {
  Object.defineProperty(el, "scrollWidth", { configurable: true, value: scroll });
  Object.defineProperty(el, "clientWidth", { configurable: true, value: client });
}

describe("the app's tooltip for a marked element (#882)", () => {
  it("opens on hover and goes when the pointer moves on", () => {
    const { shown, getByText } = page(
      <>
        <button data-tip="Drag to reorder">grip</button>
        <span>elsewhere</span>
      </>,
    );
    expect(shown()).toBeNull();
    hover(getByText("grip"));
    expect(shown()).toBe("Drag to reorder");
    hover(getByText("elsewhere"));
    expect(shown()).toBeNull();
  });

  it("opens on keyboard focus, closes on Escape, and lets the key through", () => {
    const heard = vi.fn();
    const { shown, getByText } = page(<button data-tip="Full words">key</button>);
    window.addEventListener("keydown", heard);
    fireEvent.keyDown(document.body, { key: "Tab" });
    act(() => getByText("key").focus());
    expect(shown()).toBe("Full words");
    fireEvent.keyDown(getByText("key"), { key: "Escape" });
    expect(shown()).toBeNull();
    expect(heard).toHaveBeenCalledTimes(2);
    window.removeEventListener("keydown", heard);
  });

  it("goes on a press, stays away from the focus the press gives, and never takes the press", () => {
    const click = vi.fn();
    const { shown, getByText } = page(
      <button data-tip="Save" onClick={click}>
        key
      </button>,
    );
    const key = getByText("key");
    hover(key);
    fireEvent.pointerDown(key, { pointerType: "mouse" });
    act(() => key.focus());
    fireEvent.click(key);
    expect(shown()).toBeNull();
    expect(click).toHaveBeenCalled();
  });

  it("shows cut text only when it is cut, also from the row that holds it", () => {
    const { shown, getByText } = page(
      <button>
        <span data-tip="A very long effect name" data-tip-cut="" style={{ overflow: "hidden" }}>
          A very…
        </span>
      </button>,
    );
    const name = getByText("A very…");
    widths(name, 100, 100);
    hover(name);
    expect(shown()).toBeNull();
    widths(name, 220, 100);
    hover(document.body);
    fireEvent.keyDown(document.body, { key: "Tab" });
    act(() => name.parentElement!.focus());
    expect(shown()).toBe("A very long effect name");
  });

  it("does not open a cut tooltip when the pointer is elsewhere in a tabindex -1 region", () => {
    const { shown, getByText, getByTestId } = page(
      <main tabIndex={-1}>
        <span data-tip="ASUS TUF Gaming · Graphics card" data-tip-cut="" style={{ overflow: "hidden" }}>
          ASUS TUF Gaming · Graphics ca…
        </span>
        <div data-testid="scrim">sheet</div>
      </main>,
    );
    widths(getByText("ASUS TUF Gaming · Graphics ca…"), 221, 218);
    hover(getByTestId("scrim"));
    expect(shown()).toBeNull();
  });

  it("follows the words while open and goes with its element", async () => {
    const view = page(<button data-tip="one">key</button>);
    const key = view.getByText("key");
    hover(key);
    key.dataset.tip = "two";
    await vi.waitFor(() => expect(view.shown()).toBe("two"));
    view.rerender(<TooltipLayer />);
    await vi.waitFor(() => expect(view.shown()).toBeNull());
  });

  it("gives a text a Tab stop only while it is cut", () => {
    const wide = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(200);
    const narrow = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(100);
    const { getByText, unmount } = page(
      <p ref={cutFocus} data-tip="long" data-tip-cut="" style={{ overflow: "hidden" }}>
        cut
      </p>,
    );
    expect(getByText("cut").tabIndex).toBe(0);
    unmount();
    wide.mockReturnValue(100);
    const again = page(
      <p ref={cutFocus} data-tip="short" data-tip-cut="">
        whole
      </p>,
    );
    expect(again.getByText("whole").hasAttribute("tabindex")).toBe(false);
    wide.mockRestore();
    narrow.mockRestore();
  });
});

describe("the tooltip stays off a drag (#882, the #384 class)", () => {
  const at = (el: Element, type: "pointerOver" | "pointerDown" | "pointerUp", x: number, buttons = 0) =>
    fireEvent[type](el, { pointerType: "mouse", clientX: x, clientY: 10, buttons });

  it("opens nothing while a button is held, nor on the drop until another control", () => {
    const { shown, getByText } = page(
      <>
        <button data-tip="Gaming moves with the arrows">
          <span data-tip="Drag to reorder">grip</span>Gaming
        </button>
        <button data-tip="Focus moves with the arrows">Focus</button>
      </>,
    );
    const chip = getByText("Gaming");
    at(getByText("grip"), "pointerOver", 10);
    at(getByText("grip"), "pointerDown", 10, 1);
    // Pointer capture moves the target to the chip, which has its own words.
    at(chip, "pointerOver", 11, 1);
    expect(shown()).toBeNull();
    at(chip, "pointerOver", 90, 1);
    at(chip, "pointerUp", 90);
    at(chip, "pointerOver", 90);
    expect(shown()).toBeNull();
    at(getByText("Focus"), "pointerOver", 140);
    expect(shown()).toBe("Focus moves with the arrows");
  });
});
