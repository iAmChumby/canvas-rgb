import { describe, expect, it } from "vitest";
import { runEffectLabel } from "@/shell/Shell";
import type { ScenesResponse } from "@/proto/ScenesResponse";

// #936 A-005: running an effect from quick search puts it on every group of the
// active scene, so the row says so when the scene has several groups.
describe("the quick-search run label", () => {
  const multi = {
    active: "gaming",
    scenes: [
      {
        id: "gaming",
        name: "Gaming",
        rev: 1,
        groups: [
          { id: "a", name: "A", members: ["x"], plays: { type: "effect", effect: "aurora", props: {} }, mode: "flow_across", brightness: 100 },
          { id: "b", name: "B", members: ["y"], plays: { type: "off" }, mode: "flow_across", brightness: 100 },
        ],
      },
    ],
    group_states: [],
  } as unknown as ScenesResponse;

  it("says on every group when the active scene has several groups", () => {
    expect(runEffectLabel("Aurora", multi)).toBe("Run Aurora on every group");
  });

  it("says just Run when there is one group or no scene", () => {
    const one = structuredClone(multi);
    one.scenes[0]!.groups = one.scenes[0]!.groups.slice(0, 1);
    expect(runEffectLabel("Aurora", one)).toBe("Run Aurora");
    expect(runEffectLabel("Aurora", null)).toBe("Run Aurora");
  });
});
