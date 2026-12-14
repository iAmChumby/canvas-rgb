import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NameField } from "@/components/NameField";

afterEach(cleanup);

function setup(over: Partial<ComponentProps<typeof NameField>> = {}) {
  const onEnter = vi.fn();
  const onEscape = vi.fn();
  const onChange = vi.fn();
  render(
    <NameField
      value="Fan 1"
      label="Name for Fan 1"
      caption="Device name"
      onChange={onChange}
      onEnter={onEnter}
      onEscape={onEscape}
      {...over}
    />,
  );
  return { onEnter, onEscape, onChange, field: screen.getByRole("textbox", { name: "Device name" }) };
}

describe("NameField", () => {
  it("draws its caption as a real label, and the field answers to it", () => {
    setup();
    const caption = screen.getByText("Device name");
    expect(caption.tagName).toBe("LABEL");
    expect(caption.getAttribute("for")).toBe(screen.getByRole("textbox", { name: "Device name" }).id);
  });

  it("does not commit on blur by default: a save wired to Enter waits for the person", () => {
    const { onEnter, field } = setup();
    fireEvent.change(field, { target: { value: "Top intake" } });
    fireEvent.blur(field);
    expect(onEnter).not.toHaveBeenCalled();
  });

  it("commits on blur when the caller asks for it, as an in-place rename does", () => {
    const { onEnter, field } = setup({ commitOnBlur: true });
    fireEvent.change(field, { target: { value: "Top intake" } });
    fireEvent.blur(field);
    expect(onEnter).toHaveBeenCalledTimes(1);
  });

  it("Escape cancels, and the blur after it commits nothing", () => {
    const { onEnter, onEscape, field } = setup({ commitOnBlur: true });
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onEscape).toHaveBeenCalledTimes(1);
    fireEvent.blur(field);
    expect(onEnter).not.toHaveBeenCalled();
  });

  it("Enter commits once, even if the field is still mounted when it blurs", () => {
    const { onEnter, field } = setup({ commitOnBlur: true });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.blur(field);
    expect(onEnter).toHaveBeenCalledTimes(1);
  });
});
