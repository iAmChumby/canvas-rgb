import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { refreshAll } from "@/lib/store";
import { editorContent } from "@/test/editor";
import { waitForEditorGuard } from "@/test/historyGuard";
import { EffectsView } from "@/views/EffectsView";

// The editor at 390 px (D2.2): the code is a full-screen layer over the pushed sheet, closed on
// load, with Back, and the sheet's own Back still asks before unsaved edits are left.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=html");
  window.matchMedia = ((query: string) => ({
    matches: query.includes("max-width: 720px"),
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
  Range.prototype.getClientRects = (() =>
    ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList) as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = (() =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect) as typeof Range.prototype.getBoundingClientRect;
});

afterEach(cleanup);
beforeEach(() => {
  // The remembered code-pane choice belongs to one open, not to the next test.
  window.localStorage.clear();
});

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);

/** The pushed sheet with the sample effect, before any editing. */
async function openSheet() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Open Sample HTML" }));
  await screen.findByRole("heading", { name: "Sample HTML" });
}

async function mount() {
  await openSheet();
  fireEvent.click(screen.getByRole("button", { name: "Edit code" }));
  await screen.findByTestId("effect-editor");
}

const layer = () => screen.queryByRole("dialog", { name: "The effect's code" });

describe("the editor at 390 px", () => {
  it("opens with the code closed, shows it as a layer, and Back returns to the effect", async () => {
    await mount();
    expect(layer()).toBeNull();
    expect(screen.getByRole("button", { name: "Show code" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show code" }));
    expect(layer()).toBeTruthy();
    await screen.findByTestId("effect-code");
    fireEvent.click(screen.getByRole("button", { name: "Back to the effect" }));
    expect(layer()).toBeNull();
    // The editor is still there, with its preview and its actions. On a phone the way out is
    // the sheet's Back, so there is no separate Done to crowd the row.
    expect(screen.getByTestId("effect-editor")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try on the lights" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  });

  it("drops a failed source read when the sheet's Back leaves it", async () => {
    setState("html,source-fail");
    await openSheet();
    fireEvent.click(screen.getByRole("button", { name: "Edit code" }));
    expect(await screen.findByText("The code could not be read")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
    // The sheet is gone; opening the effect again shows its detail, not the old error.
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Sample HTML" })).toBeNull());
    fireEvent.click(await screen.findByRole("button", { name: "Open Sample HTML" }));
    await screen.findByRole("heading", { name: "Sample HTML" });
    expect(screen.queryByText("The code could not be read")).toBeNull();
    setState("html");
  });

  it("keeps one Save reachable while the draft banner shows the status", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    fireEvent.click(screen.getByRole("button", { name: "Show code" }));
    const layer = await screen.findByRole("dialog", { name: "The effect's code" });
    const save = within(layer).getByRole("button", { name: "Save" });
    expect(save.className).not.toContain("btn-primary");
    // The banner carries the status and Stop only: it never offers a second Save.
    const banner = screen.getByText("Trying it on the lights.").closest(".eff-draft") as HTMLElement;
    expect(within(banner).queryByRole("button", { name: "Save" })).toBeNull();
    expect(within(banner).getByRole("button", { name: "Stop" })).toBeTruthy();
  });

  it("asks inside the code layer when Back is pressed there", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Show code" }));
    const layer = await screen.findByRole("dialog", { name: "The effect's code" });
    const content = await editorContent();
    content.focus();
    fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { getData: () => "<!-- an edit -->" } });
    });
    // The guard entry and listener land in the dirty effect after the paste.
    await waitForEditorGuard();
    window.history.back();
    const prompt = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    // The layer stays up, and the question is inside it, not behind it.
    expect(layer.contains(prompt)).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect(screen.getByRole("dialog", { name: "The effect's code" })).toBeTruthy();
  });

  it("asks before the sheet's Back leaves unsaved edits", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Show code" }));
    const content = await screen.findByTestId("effect-code");
    const editor = await editorContent(content);
    editor.focus();
    fireEvent.keyDown(editor, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(editor, { clipboardData: { getData: () => "<html></html>" } });
    });
    fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
    expect(await screen.findByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull());
  });

  // #722: the code layer is a dialog, so Escape closes it from inside and gives the keyboard back.
  it("closes the code layer on Escape and gives the keyboard back to Show code", async () => {
    await mount();
    const show = screen.getByRole("button", { name: "Show code" });
    show.focus();
    fireEvent.click(show);
    const layerEl = await screen.findByRole("dialog", { name: "The effect's code" });
    await screen.findByTestId("effect-code");
    expect(layerEl.contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    await waitFor(() => expect(layer()).toBeNull());
    expect(document.activeElement).toBe(show);
  });

  it("Escape in the unsaved prompt keeps the code layer and keeps editing", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Show code" }));
    const layer = await screen.findByRole("dialog", { name: "The effect's code" });
    const content = await editorContent();
    content.focus();
    fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { getData: () => "<!-- an edit -->" } });
    });
    await waitForEditorGuard();
    window.history.back();
    const prompt = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    expect(layer.contains(prompt)).toBe(true);
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.getByRole("dialog", { name: "The effect's code" })).toBeTruthy();
  });
});
