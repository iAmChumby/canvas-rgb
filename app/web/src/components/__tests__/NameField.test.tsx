import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NameField } from "@/components/NameField";

afterEach(cleanup);

function setup() {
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
    />,
  );
  return { onEnter, onEscape, onChange, field: screen.getByRole("textbox", { name: "Name for Fan 1" }) };
}

describe("NameField", () => {
  it("draws its caption as visible text", () => {
    setup();
    expect(screen.getByText("Device name")).toBeTruthy();
  });

  it("commits a typed name when the field loses focus, so it never looks saved while it is not", () => {
    const { onEnter, field } = setup();
    fireEvent.change(field, { target: { value: "Top intake" } });
    fireEvent.blur(field);
    expect(onEnter).toHaveBeenCalledTimes(1);
  });

  it("Escape cancels, and the blur after it commits nothing", () => {
    const { onEnter, onEscape, field } = setup();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onEscape).toHaveBeenCalledTimes(1);
    fireEvent.blur(field);
    expect(onEnter).not.toHaveBeenCalled();
  });

  it("Enter commits once, even if the field is still mounted when it blurs", () => {
    const { onEnter, field } = setup();
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.blur(field);
    expect(onEnter).toHaveBeenCalledTimes(1);
  });
});
