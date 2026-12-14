import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { DaemonDown } from "@/components/DaemonDown";

afterEach(cleanup);

describe("the page shown when canvas-rgb is not answering (#735)", () => {
  it("keeps the ticked list for what works and gives the advice as plain words", () => {
    const { container } = render(<DaemonDown onRetry={async () => undefined} />);
    const keeps = container.querySelector(".state-page-keeps");
    // A green tick is a success mark: the instruction must not wear one.
    expect(keeps?.textContent ?? "").not.toContain("Save diagnostics");
    expect(container.textContent).toContain("If it keeps stopping, save diagnostics and report the problem.");
  });
});
