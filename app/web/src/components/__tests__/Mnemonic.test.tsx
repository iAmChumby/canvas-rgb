import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Button } from "@/components/Button";
import { Mnemonic } from "@/components/Mnemonic";

// A key is a flex box with a gap between its items. The underlined letter must sit inside one
// element with the rest of its word, or the gap splits the word on screen ("L ater").
describe("Mnemonic", () => {
  it("keeps the underlined letter in one element with the rest of its word", () => {
    const { container } = render(
      <Button>
        <Mnemonic text="Later" letter="L" />
      </Button>,
    );
    const u = container.querySelector("u");
    expect(u?.textContent).toBe("L");
    expect(u?.parentElement?.tagName).toBe("SPAN");
    expect(u?.parentElement?.textContent).toBe("Later");
  });

  it("leaves a label without the letter as plain text", () => {
    const { container } = render(<Mnemonic text="Close" letter="x" />);
    expect(container.querySelector("u")).toBeNull();
    expect(container.textContent).toBe("Close");
  });
});
