import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { refreshAll } from "@/lib/store";
import { editorContent, editorSource } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// Issue #731, against the demo backend: a new effect has one Name. The field shows
// the code's <title>; typing in the field rewrites that line; editing the title in
// the code updates the field; the file name under it is derived, read-only, and a
// name another window took makes the file name editable in the clash prompt.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=html,stock");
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

afterEach(cleanup);

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);

async function mount() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
  await screen.findByRole("button", { name: "Solid" });
}

async function openBlank() {
  await mount();
  fireEvent.click(screen.getByRole("button", { name: "New effect" }));
  const menu = await screen.findByRole("dialog", { name: "New effect" });
  // The Code choice, then Blank effect in the chooser.
  fireEvent.click(within(menu).getByRole("button", { name: "HTML effect" }));
  await screen.findByTestId("new-effect");
  fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
  await screen.findByTestId("effect-code");
}

const imports = () =>
  ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);

describe("a new effect's one name (#731)", () => {
  it("shows the title in a Name field and the derived file name read-only", async () => {
    await openBlank();
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    expect(field.value).toBe("My effect");
    // The caption is a real, visible label tied to the field, with the heading kept.
    const caption = screen.getByText("Name", { selector: "label" });
    expect(caption.textContent?.trim()).toBe("Name");
    expect(caption.contains(field)).toBe(true);
    expect(screen.getByRole("heading", { name: "My effect" })).toBeTruthy();
    expect(screen.queryByLabelText("File name")).toBeNull();
    expect(screen.getByText("my-effect.html")).toBeTruthy();
  });

  it("typing the Name rewrites the title line and the derived file name", async () => {
    await openBlank();
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Sunset Glow" } });
    await waitFor(async () => expect(await editorSource()).toContain("<title>Sunset Glow</title>"));
    expect(screen.getByText("sunset-glow.html")).toBeTruthy();
  });

  it("editing the title in the code updates the Name field", async () => {
    await openBlank();
    const before = await editorSource();
    const content = await editorContent();
    content.focus();
    fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(content, {
        clipboardData: { getData: () => before.replace("<title>My effect</title>", "<title>Code Name</title>") },
      });
    });
    await waitFor(() => expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Code Name"));
    expect(screen.getByText("code-name.html")).toBeTruthy();
  });

  it("renaming in the code does not rebuild the editor: its view and undo history survive (A-007)", async () => {
    await openBlank();
    const before = await editorSource();
    const content = await editorContent();
    content.focus();
    fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(content, {
        clipboardData: { getData: () => before.replace("<title>My effect</title>", "<title>Code Name</title>") },
      });
    });
    // The name (and with it the editor's label) follows the code.
    await waitFor(() => expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Code Name"));

    // The same view is still there, now carrying the new label: a rebuilt view would be a new
    // node with no memory of the paste.
    expect(await editorContent()).toBe(content);
    expect(content.getAttribute("aria-label")).toBe("The code of Code Name");

    // Undo still reaches the paste: the history was not thrown away by the rename.
    fireEvent.keyDown(content, { key: "z", code: "KeyZ", keyCode: 90, ctrlKey: true });
    await waitFor(async () => expect(await editorSource()).toContain("<title>My effect</title>"));
  });

  it("escapes a typed name in the code and keeps it readably in the field", async () => {
    await openBlank();
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Fish & Chips" } });
    await waitFor(async () =>
      expect(await editorSource()).toContain("<title>Fish &amp; Chips</title>"),
    );
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Fish & Chips");
    const seen = imports();
    seen.length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull());
    expect(seen.at(-1)?.file_name).toBe("fish-chips.html");
  });

  it("shows a free file name before save when the plain one is taken", async () => {
    await openBlank();
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Ink Drop" } });
    expect(screen.getByText("ink-drop 2.html")).toBeTruthy();
    const seen = imports();
    seen.length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull());
    expect(screen.queryByText(/^file exists$/i)).toBeNull();
    expect(seen.at(-1)?.file_name).toBe("ink-drop 2.html");
  });

  it("makes the file name editable in the clash prompt when another window took it", async () => {
    setState("html,stock,import-clash");
    await openBlank();
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Race Car" } });
    const seen = imports();
    seen.length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("file exists")).toBeTruthy();
    const fileField = screen.getByLabelText("File name") as HTMLInputElement;
    expect(fileField.value).toBe("race-car.html");
    fireEvent.change(fileField, { target: { value: "race-car-2.html" } });
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    expect(await screen.findByRole("button", { name: "Race Car" })).toBeTruthy();
    expect(seen.at(-1)?.file_name).toBe("race-car-2.html");
    setState("html,stock");
  });
});
