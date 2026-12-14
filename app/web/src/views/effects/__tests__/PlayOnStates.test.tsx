// The Play on control's own states: what its key says, what clearing a tick does, and the
// popover's heading and commit row. The whole-page path lives in EffectsPlayOn.test.tsx.

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { PlayOn } from "@/views/effects/PlayOn";
import type { Group } from "@/proto/Group";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterEach(cleanup);

const groups: Group[] = ["Case fans", "Memory", "Graphics card", "Cooler and desk"].map((name, i) => ({
  id: `g-${i}`,
  name,
  members: [`openrgb:strip-1#z${i}`],
  plays: { type: "off" },
  mode: "flow_across",
  brightness: 100,
}));

function mount(props: { playing?: string[] } = {}) {
  const onPlay = vi.fn();
  render(
    <PlayOn
      effect="aurora"
      groups={groups}
      playing={props.playing ?? []}
      groupsKnown
      html={false}
      busy={false}
      onPlay={onPlay}
    />,
  );
  return { onPlay };
}

describe("Play on", () => {
  it("keeps the count out of the key's label, as its own readable line", () => {
    mount({ playing: ["Case fans"] });
    // The action is the label; the state is separate text that can wrap.
    expect(screen.getByRole("button", { name: "Play on …" })).toBeTruthy();
    expect(screen.getByText("Playing on 1 of 4 groups")).toBeTruthy();
  });

  it("clearing a ticked group leaves every other group ticked", () => {
    const { onPlay } = mount();
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    // All are ticked through the "Every group" shortcut.
    expect(within(dialog).getByRole("checkbox", { name: "Memory" }).getAttribute("aria-checked")).toBe("true");

    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Memory" }));

    // The pressed row clears; the others keep their state.
    expect(within(dialog).getByRole("checkbox", { name: "Memory" }).getAttribute("aria-checked")).toBe("false");
    expect(within(dialog).getByRole("checkbox", { name: "Case fans" }).getAttribute("aria-checked")).toBe("true");
    expect(within(dialog).getByRole("checkbox", { name: "Graphics card" }).getAttribute("aria-checked")).toBe("true");
    expect(within(dialog).getByRole("checkbox", { name: "Cooler and desk" }).getAttribute("aria-checked")).toBe("true");

    fireEvent.click(within(dialog).getByRole("button", { name: "Play" }));
    expect(onPlay).toHaveBeenCalledWith(["Case fans", "Graphics card", "Cooler and desk"]);
  });

  it("names its popover with a real heading", () => {
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    expect(within(dialog).getByRole("heading", { name: "Play on" }).tagName).toBe("H2");
  });
});
