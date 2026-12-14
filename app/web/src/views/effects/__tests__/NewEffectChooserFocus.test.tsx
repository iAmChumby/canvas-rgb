// The phone's "New HTML effect" chooser is a dialog over the editor (#722): it takes the
// keyboard when it opens, Tab stays inside, Escape goes back, and it gives the keyboard back
// when it goes. On a wide window it is no dialog at all: the page is the editor's own.

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NewEffectChooser } from "@/views/effects/NewEffectChooser";
import type { EffectSummary } from "@/proto/EffectSummary";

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
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
});

afterEach(cleanup);

const EFFECTS: EffectSummary[] = [
  { id: "html:sample", name: "Sample", description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" },
];

/** The chooser in a window: narrow is the phone, where it is a dialog. */
function show(narrow = true) {
  const onCancel = vi.fn();
  render(
    <NewEffectChooser
      effects={EFFECTS}
      busy={null}
      error={null}
      narrow={narrow}
      onBlank={() => {}}
      onCopy={() => {}}
      onCancel={onCancel}
    />,
  );
  return onCancel;
}

describe("the phone's new-effect chooser (#722)", () => {
  it("takes the keyboard, wraps Tab, and goes back on Escape", async () => {
    const onCancel = show();
    const dialog = screen.getByRole("dialog", { name: "New HTML effect" });
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    const items = Array.from(dialog.querySelectorAll<HTMLElement>("button:not([disabled])"));
    const first = items[0]!;
    const last = items[items.length - 1]!;
    // Tab from the last control wraps to the first, and Shift+Tab from the first wraps back.
    last.focus();
    fireEvent.keyDown(document, { key: "Tab" });
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(last);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("is no dialog on a wide window: no trap and no Escape", () => {
    const onCancel = show(false);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(document.body);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancel).not.toHaveBeenCalled();
  });
});
