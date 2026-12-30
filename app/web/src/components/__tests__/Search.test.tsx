import { describe, expect, it } from "vitest";
import { matchEffect } from "@/components/Search";

describe("effect search matching", () => {
  it("a one-letter query matches only names and descriptions containing that letter", () => {
    expect(matchEffect("q", "Rainbow Glow", "bright colors")).toBeNull();
    expect(matchEffect("z", "Rainbow Glow", "sleepy mist")).toBeNull();
    expect(matchEffect("q", "Quiet Bloom", "bright colors")).not.toBeNull();
    expect(matchEffect("q", "Rainbow Glow", "a quiet field")).not.toBeNull();
  });

  it("a two-letter query does not use one-letter-wrong matching", () => {
    // "ra" in "Rainbow" differs from "rz" by one letter, so one-wrong would match before the fix.
    expect(matchEffect("rz", "Rainbow Glow", "bright colors")).toBeNull();
    expect(matchEffect("ra", "Rainbow Glow", "bright colors")).not.toBeNull();
  });

  it("a longer word still matches with one letter wrong", () => {
    expect(matchEffect("raindow", "Rainbow Glow", "bright colors")).not.toBeNull();
  });

  it("loose letters in a description stay inside one word", () => {
    expect(matchEffect("fi", "White", "A white of the color temperature you pick")).toBeNull();
    const found = matchEffect("fi", "Rain", "Drops falling from the top")!.excerpt!;
    expect(found.ranges.map(([a, b]) => found.text.slice(a, b))).toEqual(["falli"]);
  });
});
