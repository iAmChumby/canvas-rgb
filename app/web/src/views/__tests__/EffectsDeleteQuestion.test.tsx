import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { api } from "@/lib/endpoints";
import { refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The delete question on an effect's inspector: it names the effect and says what the delete
// loses. Its own file, because the demo backend's state is built once from the first URL read
// in a file, and this question needs the stock HTML effects (`?state=stock`).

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
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(cleanup);

const mount = async () => {
  window.history.replaceState({}, "", "/effects/?state=stock");
  await act(async () => {
    await refreshAll();
  });
  return render(
    <>
      {/* The page's name lives in the status strip, so a page on its own needs a strip. */}
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
};

describe("the delete question", () => {
  it("names the effect and says what deleting it loses", async () => {
    const view = await mount();
    fireEvent.click(await view.findByRole("button", { name: "Ink Drop" }));
    // The panel still shows the previous effect while this one's detail loads (#918 A-122).
    await screen.findByRole("heading", { name: "Ink Drop" });
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    expect(
      await screen.findByText(
        "Delete Ink Drop? Its file is removed from the effects folder; the message after it offers Undo.",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Delete Ink Drop" })).toBeTruthy();
    // Keeping it closes the question and the effect stays in the library.
    fireEvent.click(screen.getByRole("button", { name: "Keep it" }));
    expect(screen.queryByRole("button", { name: "Delete Ink Drop" })).toBeNull();
    expect(screen.getByRole("button", { name: "Delete effect" })).toBeTruthy();
  });

  it("names the stacks that use the effect, as a layer or a mask", async () => {
    const view = await mount();
    const layer = { id: "l1", name: "One", props: {}, area: { kind: "canvas" as const }, blend: "normal" as const, opacity: 100, visible: true };
    await api.putStack("stack:Under", { rev: 0, id: "stack:Under", layers: [{ ...layer, effect: "html:ink-drop" }] });
    await api.putStack("stack:Over", {
      rev: 0,
      id: "stack:Over",
      layers: [{ ...layer, effect: "solid", mask: { effect: "html:ink-drop", source: "luma", invert: false, amount: 100, props: {} } }],
    });
    fireEvent.click(await view.findByRole("button", { name: "Ink Drop" }));
    // The panel still shows the previous effect while this one's detail loads (#918 A-122).
    await screen.findByRole("heading", { name: "Ink Drop" });
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    expect(
      await screen.findByText(/^Delete Ink Drop\? The stacks .*(Under and Over|Over and Under) use it and will play without it\. /),
    ).toBeTruthy();
  });
});
