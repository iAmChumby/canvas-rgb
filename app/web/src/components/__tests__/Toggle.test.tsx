import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { Toggle } from "@/components/Toggle";

afterEach(cleanup);

describe("Toggle", () => {
  it("says its state in a word beside the switch, not only by colour and thumb side", () => {
    const { rerender } = render(<Toggle checked={false} label="Runs the other way" onChange={() => {}} />);
    expect(screen.getByText("Off")).toBeTruthy();

    rerender(<Toggle checked label="Runs the other way" onChange={() => {}} />);
    expect(screen.getByText("On")).toBeTruthy();
    // The word is for the eye: the switch's aria-checked already says the state to assistive tech.
    expect(screen.getByRole("switch", { name: "Runs the other way" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText("On").getAttribute("aria-hidden")).toBe("true");
  });
});
