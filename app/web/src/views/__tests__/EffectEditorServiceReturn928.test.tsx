import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshAll } from "@/lib/store";
import { editorContent, editorSource } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// #928: the effect editor's preview fails while the service is not answering and stays failed
// until the person presses Try again. When the service answers again, the editor sends the
// preview by itself and the leftover error goes.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=html");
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
  } as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
  Range.prototype.getClientRects = (() =>
    ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList) as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = (() =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect) as typeof Range.prototype.getBoundingClientRect;
});

afterEach(() => {
  cleanup();
  patchSnap({ statusError: null, statusFault: null });
  vi.restoreAllMocks();
});

async function mount() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Sample HTML" }));
  await screen.findByRole("heading", { name: "Sample HTML" });
  const edit = screen.getByRole("button", { name: "Edit code" }) as HTMLButtonElement;
  expect(edit.disabled).toBe(false);
  fireEvent.click(edit);
  await screen.findByTestId("effect-editor");
  await screen.findByTestId("effect-code");
}

async function replaceSource(text: string) {
  const content = await editorContent();
  content.focus();
  fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
  await act(async () => {
    fireEvent.paste(content, { clipboardData: { getData: () => text } });
  });
}

describe("the effect editor when the service answers again (#928)", () => {
  it("resends the preview by itself and clears the did-not-answer error", async () => {
    await mount();
    const original = api.previewEffect;
    let down = false;
    let calls = 0;
    const spy = vi.spyOn(api, "previewEffect").mockImplementation((...args: Parameters<typeof original>) => {
      calls += 1;
      if (down) {
        return Promise.reject(
          new ApiFailure(0, "unreachable", "canvas-rgb did not answer. It may be stopped."),
        );
      }
      return original.apply(api, args);
    });

    try {
      down = true;
      await replaceSource(`${await editorSource()}\n<!-- edited while the service goes away -->\n`);
      expect(await screen.findByText(/canvas-rgb did not answer/)).toBeTruthy();
      const callsWhileDown = calls;
      expect(callsWhileDown).toBeGreaterThan(0);

      // The outage is declared, then the service answers again (same process or restarted).
      await act(async () => {
        patchSnap({ statusError: "canvas-rgb did not answer" });
      });
      down = false;
      await act(async () => {
        patchSnap({ statusError: null });
      });

      // No edit, no Try again press: the preview was sent again by itself and renders.
      await waitFor(() => expect(calls).toBeGreaterThan(callsWhileDown));
      await waitFor(() => expect(screen.queryByText(/canvas-rgb did not answer/)).toBeNull());

      // And a save now works: the edited source is written with the save the toolbar offers.
      const importSpy = vi.spyOn(api, "importEffect");
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(importSpy).toHaveBeenCalled());
    } finally {
      spy.mockRestore();
    }
  }, 60_000);
});
