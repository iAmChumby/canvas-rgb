import { describe, expect, it } from "vitest";

import { splitLine } from "@/views/chain/CountStep";

// The line beside the device count is read while someone checks the app understood their
// hardware, so each unit is pluralised on its own (WR109): the singular only at exactly one.
describe("splitLine", () => {
  it("says one LED, not one LEDs, on a single fan", () => {
    expect(splitLine(1, 1)).toBe("1 device, 1 LED: 1 each.");
  });

  it("keeps the plural everywhere else", () => {
    expect(splitLine(2, 1)).toBe("1 device, 2 LEDs: 2 each.");
    expect(splitLine(36, 3)).toBe("3 devices, 36 LEDs: 12 each.");
  });

  it("pluralises the uneven line's LEDs and its verb too", () => {
    expect(splitLine(7, 2)).toBe("7 LEDs do not split evenly. The first 1 device gets 4, the rest get 3.");
    expect(splitLine(1, 1)).not.toMatch(/LED do/);
  });
});
