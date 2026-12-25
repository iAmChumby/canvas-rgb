import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { refreshAll } from "@/lib/store";
import { editorContent, editorSource, lintMarker } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// Edit mode of the Effects inspector (issue #2, D2.2) against the demo backend: `?state=html`
// puts the sample user effect in the library, and `source-error` makes its source throw where
// the runtime would stop, so the preview's error and its gutter are real.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=html,source-error");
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
  // jsdom has no layout: CodeMirror measures text with a Range, and a Range without client
  // rects throws on the first measure. Zero rects are enough for the DOM to render.
  Range.prototype.getClientRects = (() =>
    ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList) as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = (() =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect) as typeof Range.prototype.getBoundingClientRect;
});

afterEach(cleanup);

async function mount() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Sample HTML" }));
  // The pane keeps the previous effect's detail until the new one lands; its Edit code is
  // disabled while it does. Wait for the loaded effect's own heading.
  await screen.findByRole("heading", { name: "Sample HTML" });
  const edit = screen.getByRole("button", { name: "Edit code" }) as HTMLButtonElement;
  expect(edit.disabled).toBe(false);
  fireEvent.click(edit);
  await screen.findByTestId("effect-editor");
  await screen.findByTestId("effect-code");
}

// The source as the editor holds it (awaited: the editor mounts after the host div).
async function source() {
  return editorSource();
}

/** Types by replacing the whole document: select all, then paste over it. */
async function replaceSource(text: string) {
  const content = await editorContent();
  content.focus();
  fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
  await act(async () => {
    fireEvent.paste(content, { clipboardData: { getData: () => text } });
  });
}

describe("the effect editor", () => {
  it("opens the effect's source in the code pane and closes with Close", async () => {
    await mount();
    expect(await source()).toContain("<title>Sample HTML</title>");
    expect(screen.getAllByText("fixture-sample.html").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByTestId("effect-editor")).toBeNull();
    expect(await screen.findByRole("button", { name: "Edit code" })).toBeTruthy();
  });

  it("asks Save or Discard before leaving unsaved edits", async () => {
    await mount();
    await replaceSource(`${await source()}\n<!-- an edit that was not saved -->\n`);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(await screen.findByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect(screen.getByTestId("effect-editor")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    expect(screen.queryByTestId("effect-editor")).toBeNull();
  });

  it("the save prompt takes the keyboard, traps Tab and answers Escape (A-118)", async () => {
    await mount();
    await replaceSource(`${await source()}\n<!-- an edit that was not saved -->\n`);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Unsaved changes" });

    // The keyboard is moved into the prompt when it opens.
    expect(dialog.contains(document.activeElement)).toBe(true);

    // Tab wraps inside the prompt instead of walking out into the page behind it.
    const keep = within(dialog).getByRole("button", { name: "Keep editing" });
    keep.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Save" }));
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(keep);

    // Escape is Keep editing: the prompt closes and the editor stays.
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("alertdialog", { name: "Unsaved changes" })).toBeNull();
    expect(screen.getByTestId("effect-editor")).toBeTruthy();
  });

  it("Alt+D discards from the unsaved prompt (#723)", async () => {
    await mount();
    await replaceSource(`${await source()}\n<!-- an edit that was not saved -->\n`);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    fireEvent.keyDown(window, { key: "Alt" });
    fireEvent.keyDown(window, { key: "d", altKey: true });
    expect(screen.queryByTestId("effect-editor")).toBeNull();
  });

  it("Alt+R does not revert behind the unsaved prompt, and Alt+D still discards (#723)", async () => {
    await mount();
    await replaceSource(`${await source()}\n<!-- an edit that was not saved -->\n`);
    const edited = await source();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    fireEvent.keyDown(window, { key: "Alt" });
    fireEvent.keyDown(window, { key: "r", altKey: true });
    // No native access key is left for the browser to fire behind the prompt.
    expect(document.querySelector("[accesskey]")).toBeNull();
    // The prompt is still asking, and the code is still the edited code: the toolbar's Revert
    // behind it did not run.
    expect(screen.getByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    expect(await source()).toBe(edited);
    fireEvent.keyDown(window, { key: "d", altKey: true });
    expect(screen.queryByTestId("effect-editor")).toBeNull();
  });

  it("marks the daemon's error line in the gutter and its list", async () => {
    await mount();
    // The demo's source-error throws inside the draw callback; the preview answers with the
    // runtime's script-relative line, and the editor adds the script tag's line.
    const row = await screen.findByRole("button", { name: /line \d+/ });
    const shown = Number(/line (\d+)/.exec(row.textContent ?? "")?.[1]);
    const throwLine = (await source())
      .split("\n")
      .findIndex((line) => line.includes("throw new Error")) + 1;
    expect(shown).toBe(throwLine);
    expect(await lintMarker()).toBeTruthy();
    expect(row.textContent).toContain("threw where the runtime stopped");
  });
});

// #473: code typed while the write is out is not on disk, so the editor stays open with it.
describe("typing while the effect's save is out", () => {
  it("keeps the editor open with the later code", async () => {
    window.history.replaceState({}, "", "/effects/?state=html");
    await mount();
    const real = api.importEffect;
    let go!: () => void;
    const gate = new Promise<void>((resolve) => (go = resolve));
    const write = vi.spyOn(api, "importEffect").mockImplementationOnce(async (...args) => {
      await gate;
      return real(...args);
    });
    await replaceSource(`${await source()}\n<script>// sent</script>\n`);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    const ask = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    fireEvent.click(within(ask).getByRole("button", { name: /^Save/ }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    await replaceSource(`${await source()}\n<!-- typed during the write -->\n`);
    await act(async () => go());
    await act(() => new Promise<void>((r) => setTimeout(r, 1500)));
    expect(screen.queryByTestId("effect-editor")).toBeTruthy();
    expect(await source()).toContain("typed during the write");
    expect(screen.getByText("Saved. You made more changes since, so this page is still open.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(await screen.findByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    write.mockRestore();
  });
});

describe("the effect's Save with a reply of the daemon's own (#473)", () => {
  it("closes the editor when nothing was edited since", async () => {
    window.history.replaceState({}, "", "/effects/?state=html");
    await mount();
    const real = api.importEffect;
    const write = vi
      .spyOn(api, "importEffect")
      .mockImplementationOnce(async (...args) => structuredClone(await real(...args)));
    await replaceSource(`${await source()}\n<script>// sent</script>\n`);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    const ask = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    fireEvent.click(within(ask).getByRole("button", { name: /^Save/ }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull());
    write.mockRestore();
  });
});
