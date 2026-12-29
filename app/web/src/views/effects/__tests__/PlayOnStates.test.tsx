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
  it("names the group that already plays the effect, never its id", () => {
    mount({ playing: ["g-0"] });
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    expect(within(dialog).getByText("Case fans already plays it and keeps its own values.")).toBeTruthy();
    expect(dialog.textContent).not.toContain("g-0");
  });

  it("keeps the count out of the key's label, as its own readable line", () => {
    mount({ playing: ["g-0"] });
    // The action is the label; the state is separate text that can wrap.
    expect(screen.getByRole("button", { name: "Play on …" })).toBeTruthy();
    expect(screen.getByText("Playing on 1 of 4 groups")).toBeTruthy();
  });

  it("clearing a ticked group leaves every other group ticked", () => {
    const { onPlay } = mount();
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    // Nothing starts ticked; the "Every group" shortcut ticks them all.
    expect(within(dialog).getByRole("checkbox", { name: "Memory" }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Every group" }));
    expect(within(dialog).getByRole("checkbox", { name: "Memory" }).getAttribute("aria-checked")).toBe("true");

    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Memory" }));

    // The pressed row clears; the others keep their state.
    expect(within(dialog).getByRole("checkbox", { name: "Memory" }).getAttribute("aria-checked")).toBe("false");
    expect(within(dialog).getByRole("checkbox", { name: "Case fans" }).getAttribute("aria-checked")).toBe("true");
    expect(within(dialog).getByRole("checkbox", { name: "Graphics card" }).getAttribute("aria-checked")).toBe("true");
    expect(within(dialog).getByRole("checkbox", { name: "Cooler and desk" }).getAttribute("aria-checked")).toBe("true");

    fireEvent.click(within(dialog).getByRole("button", { name: "Play" }));
    expect(onPlay).toHaveBeenCalledWith(["g-0", "g-2", "g-3"]);
  });

  it("submits only groups that still exist when Play is pressed after one was deleted elsewhere", () => {
    const onPlay = vi.fn();
    const view = render(
      <PlayOn effect="aurora" groups={groups} playing={[]} groupsKnown html={false} busy={false} onPlay={onPlay} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    // Tick every group, then untick one so the choice is no longer the "every" shortcut.
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Every group" }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Memory" }));
    // While the popover stays open, another window deletes a ticked group.
    const fewer = groups.filter((g) => g.name !== "Case fans");
    view.rerender(
      <PlayOn effect="aurora" groups={fewer} playing={[]} groupsKnown html={false} busy={false} onPlay={onPlay} />,
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Play" }));
    expect(onPlay).toHaveBeenCalledWith(["g-2", "g-3"]);
  });

  it("submits no group that started playing the effect while the popover was open", () => {
    const onPlay = vi.fn();
    const view = render(
      <PlayOn effect="aurora" groups={groups} playing={[]} groupsKnown html={false} busy={false} onPlay={onPlay} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Every group" }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Memory" }));
    // Another window starts the effect on a ticked group; it is no longer addable here.
    view.rerender(
      <PlayOn
        effect="aurora"
        groups={groups}
        playing={["g-0"]}
        groupsKnown
        html={false}
        busy={false}
        onPlay={onPlay}
      />,
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Play" }));
    expect(onPlay).toHaveBeenCalledWith(["g-2", "g-3"]);
  });

  it("names its popover with a real heading", () => {
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Play on …" }));
    const dialog = screen.getByRole("dialog", { name: "Play on" });
    expect(within(dialog).getByRole("heading", { name: "Play on" }).tagName).toBe("H2");
  });
});
