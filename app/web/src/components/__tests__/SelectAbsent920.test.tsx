import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Select } from "@/components/Select";

// #920 A-072: a value that is not among the options must not pose as the first option. The
// trigger shows nothing chosen, the list marks nothing selected, and the caller's held value
// is only ever replaced by an explicit pick.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(cleanup);

const options = [
  { value: "a", label: "Alpha" },
  { value: "b", label: "Beta" },
];

function pick(value: string, onChange = vi.fn(), extra: { nameIncludesValue?: boolean; opts?: typeof options } = {}) {
  render(
    <Select
      label="Source"
      value={value}
      options={extra.opts ?? options}
      onChange={onChange}
      nameIncludesValue={extra.nameIncludesValue}
    />,
  );
  return onChange;
}

const trigger = () => screen.getByRole("combobox", { name: /Source/ });
const shownSpan = () => document.querySelector('.select-value span[data-on="true"]');

describe("a Select whose value is absent (#920 A-072)", () => {
  it("shows no option as chosen on the trigger", () => {
    pick("gone");
    expect(shownSpan()).toBeNull();
  });

  it("names no value in its accessible name", () => {
    pick("gone", vi.fn(), { nameIncludesValue: true });
    expect(trigger().getAttribute("aria-label")).toBe("Source");
  });

  it("marks nothing selected in the open list, and opening changes nothing", () => {
    const onChange = pick("gone");
    fireEvent.click(trigger());
    const rows = screen.getAllByRole("option");
    expect(rows.map((r) => r.getAttribute("aria-selected"))).toEqual(["false", "false"]);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("still sends the picked value when a row is chosen on purpose", () => {
    const onChange = pick("gone");
    fireEvent.click(trigger());
    fireEvent.click(screen.getByRole("option", { name: /Beta/ }));
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith("b");
  });

  it("with no options at all, the open trigger names no active descendant", () => {
    pick("gone", vi.fn(), { opts: [] });
    fireEvent.click(trigger());
    expect(trigger().getAttribute("aria-activedescendant")).toBeNull();
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });
});

describe("a Select whose value is present (#920 A-072)", () => {
  it("shows that option on the trigger and names it", () => {
    pick("b", vi.fn(), { nameIncludesValue: true });
    expect(shownSpan()?.textContent).toBe("Beta");
    expect(trigger().getAttribute("aria-label")).toBe("Source: Beta");
  });

  it("marks that option selected in the open list", () => {
    pick("b");
    fireEvent.click(trigger());
    const rows = screen.getAllByRole("option");
    expect(rows.map((r) => r.getAttribute("aria-selected"))).toEqual(["false", "true"]);
  });

  it("picking the already held value sends nothing", () => {
    const onChange = pick("b");
    fireEvent.click(trigger());
    fireEvent.click(screen.getByRole("option", { name: /Beta/ }));
    expect(onChange).not.toHaveBeenCalled();
  });
});
