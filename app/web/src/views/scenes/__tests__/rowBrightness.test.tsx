// #799: the row's brightness slider says what it is, in words, inside its own cell.

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/endpoints", () => ({ api: {} }));

import type { Group } from "@/proto/Group";
import { GroupRow } from "@/views/scenes/GroupRow";
import type { UseScene } from "@/views/scenes/useScene";

beforeAll(() => {
  window.matchMedia = (() => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
});
afterEach(() => cleanup());

describe("a group row's brightness", () => {
  it("has a visible word beside the slider, in the slider's own cell", () => {
    const group = { id: "g", name: "Desk", members: [], plays: { type: "off" }, mode: "flow_across", brightness: 80 } as unknown as Group;
    const noop = () => undefined;
    render(
      <GroupRow
        group={group}
        lights={[]}
        effectName="Off"
        failed={null}
        use={{} as UseScene}
        onOpen={noop}
        onBrightness={noop}
        onGripDown={noop}
        onGripDrag={noop}
        onGripKey={noop}
      />,
    );
    const cell = screen.getByRole("slider", { name: "Desk brightness" }).parentElement!;
    expect(cell.textContent).toContain("Bright");
  });
});
