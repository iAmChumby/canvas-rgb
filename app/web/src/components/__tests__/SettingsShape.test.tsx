import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { SettingsShape } from "@/components/LoadShapes";

// #933 A-264: the placeholder used two stacks where the loaded settings flow in three columns,
// so the page jumped when the data landed.

afterEach(cleanup);

describe("the settings placeholder shape", () => {
  it("lays its panels out as direct children of the loaded settings grid", () => {
    const { container } = render(<SettingsShape />);
    const grid = container.firstElementChild!;
    expect(grid.classList.contains("rd-settings-grid")).toBe(true);
    expect(grid.classList.contains("settings-shape")).toBe(true);
    const panels = [...grid.children];
    expect(panels.length).toBeGreaterThan(0);
    for (const panel of panels) expect(panel.classList.contains("panel")).toBe(true);
    expect(grid.querySelector(".stack")).toBeNull();
  });
});
