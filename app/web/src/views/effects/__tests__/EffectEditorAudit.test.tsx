import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { SAMPLE_SOURCE } from "@/lib/demoEffects";
import { refreshAll } from "@/lib/store";
import { editorContent, editorSource } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// The effect editor's audit fixes (#729, #730, #731, #733, #740, #748, #756): a kept draft
// offered back after a crash, a remembered code pane, one Save, words a person knows, and a
// preview status a screen reader hears.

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
  Range.prototype.getClientRects = (() =>
    ({ length: 0, item: () => null, [Symbol.iterator]: function* () {} }) as unknown as DOMRectList) as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = (() =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect) as typeof Range.prototype.getBoundingClientRect;
});

beforeEach(() => {
  // The kept draft and the code-pane choice outlive one test's editor, as they outlive one
  // open in the app; each test starts from none.
  window.localStorage.clear();
  window.history.replaceState({}, "", "/effects/?state=html");
});
afterEach(cleanup);

async function openEffect(note: string | RegExp = "Preview") {
  await refreshAll();
  const view = render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Sample HTML" }));
  await screen.findByRole("heading", { name: "Sample HTML" });
  fireEvent.click(screen.getByRole("button", { name: "Edit code" }));
  await screen.findByTestId("effect-editor");
  await screen.findByText(note);
  return view;
}

async function openEditor(note: string | RegExp = "Preview") {
  const view = await openEffect(note);
  await screen.findByTestId("effect-code");
  return view;
}

async function replaceSource(text: string) {
  const content = await editorContent();
  content.focus();
  fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
  await act(async () => {
    fireEvent.paste(content, { clipboardData: { getData: () => text } });
  });
}

describe("the effect editor after the audit", () => {
  it("offers the draft kept from an earlier open back after the editor went away (#740)", async () => {
    const view = await openEditor();
    await replaceSource(`${SAMPLE_SOURCE}\n<!-- kept through a crash -->\n`);
    // The keep waits for the typing to pause, as it does between keystrokes.
    await new Promise((resolve) => setTimeout(resolve, 650));
    view.unmount();

    await openEditor();
    const recover = await screen.findByRole("button", { name: /Recover the unsaved draft from/ });
    expect(screen.getByRole("button", { name: "Open the saved file" })).toBeTruthy();
    fireEvent.click(recover);
    await waitFor(async () => expect(await editorSource()).toContain("kept through a crash"));
  });

  it("starts from the saved file, and keeps no draft, when there is nothing unsaved (#740)", async () => {
    await openEditor();
    await new Promise((resolve) => setTimeout(resolve, 650));
    expect(screen.queryByRole("button", { name: /Recover the unsaved draft/ })).toBeNull();
    expect(window.localStorage.length).toBe(0);
  });

  it("remembers whether the code pane was shown (#748)", async () => {
    const view = await openEditor();
    expect(screen.getByRole("button", { name: "Hide code" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Hide code" }));
    expect(screen.queryByTestId("code-panel")).toBeNull();
    view.unmount();

    await openEffect();
    // The last choice wins over the wide window's own default.
    expect(screen.getByRole("button", { name: "Show code" })).toBeTruthy();
    expect(screen.queryByTestId("code-panel")).toBeNull();
  });

  it("has one Save while a preview runs on the lights, and the banner carries the status (#756)", async () => {
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    expect(screen.getAllByRole("button", { name: "Save" })).toHaveLength(1);
    const banner = screen.getByText("Trying it on the lights.").closest(".eff-draft") as HTMLElement;
    expect(within(banner).queryByRole("button", { name: "Save" })).toBeNull();
    expect(within(banner).getByRole("button", { name: "Stop" })).toBeTruthy();
  });

  it("keeps the trial and view keys in one group and the saves with Close in another (#756)", async () => {
    await openEditor();
    const keys = screen.getByTestId("editor-keys");
    const saves = screen.getByTestId("editor-saves");
    for (const name of ["Try on the lights", "Hide code"]) {
      expect(within(keys).getByRole("button", { name })).toBeTruthy();
    }
    for (const name of ["Save", "Save without playing", "Close"]) {
      expect(within(saves).getByRole("button", { name })).toBeTruthy();
    }
    // The groups are the two deliberate rows: no key is loose between them.
    expect(keys.contains(saves)).toBe(false);
    expect(saves.contains(keys)).toBe(false);
  });

  it("calls the lights preview by the action's name, not a draft (#731)", async () => {
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    expect(screen.getByText("On the lights (not saved)")).toBeTruthy();
    expect(screen.queryByText("Draft")).toBeNull();
  });

  it("names the busy wait without naming the background service (#730)", async () => {
    window.history.replaceState({}, "", "/effects/?state=html,preview-busy");
    await openEditor("Busy: two other previews are being drawn. Try again in a moment.");
    expect(
      await screen.findByText("Busy: two other previews are being drawn. Try again in a moment."),
    ).toBeTruthy();
    expect(screen.queryByText(/daemon/)).toBeNull();
  });

  it("names the exit Close and the settings panel Effect settings (#731, #733)", async () => {
    await openEditor();
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Done" })).toBeNull();
    expect(screen.getByRole("heading", { name: "Effect settings" })).toBeTruthy();
  });

  it("stops and restarts the live preview loop (#729)", async () => {
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Pause preview" }));
    expect(screen.getByRole("button", { name: "Play preview" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Play preview" }));
    expect(screen.getByRole("button", { name: "Pause preview" })).toBeTruthy();
  });

  it("announces the preview status politely, but not every Rendering beat (#729)", async () => {
    window.history.replaceState({}, "", "/effects/?state=html,preview-late-error");
    await openEditor();
    const live = screen.getByTestId("effect-editor").querySelector(".eff-live") as HTMLElement;
    const status = within(live).getByRole("status");
    expect(status.getAttribute("aria-live")).toBe("polite");
    await waitFor(() => expect(status.textContent).not.toBe(""));

    await replaceSource(`${SAMPLE_SOURCE}\n<!-- a change that fails to draw -->\n`);
    await waitFor(() => expect(status.textContent).toMatch(/Stale|stopped/), { timeout: 3000 });
  });
});
