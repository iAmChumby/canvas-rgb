import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { refreshAll } from "@/lib/store";
import { editorSource } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// New effect: the menu's three first-level choices, and the code path behind "Code" (D2.3)
// against the demo backend. `?state=html,stock` puts the sample user effect and the two stock
// HTML effects in the library, so both starting points are real files.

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

// The source as the editor holds it (awaited: the editor mounts after the host div).
async function source() {
  return editorSource();
}

async function mount() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      {/* New effect is a page action: it lives in the status strip, so the strip is here. */}
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
  await screen.findByRole("button", { name: "Open Solid" });
}

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);

/** The New effect menu, open. */
const menu = async () => {
  fireEvent.click(screen.getByRole("button", { name: "New effect" }));
  return screen.findByRole("dialog", { name: "New effect" });
};

/** The code path: New effect, then Code. */
const newEffect = async () => {
  const open = await menu();
  fireEvent.click(within(open).getByRole("button", { name: "Code" }));
  return screen.findByTestId("new-effect");
};

describe("a new effect", () => {
  it("New effect opens a menu with Stack, Pattern and Code", async () => {
    await mount();
    const open = await menu();
    expect(within(open).getByRole("button", { name: "Stack" })).toBeTruthy();
    expect(within(open).getByRole("button", { name: "Pattern" })).toBeTruthy();
    expect(within(open).getByRole("button", { name: "Code" })).toBeTruthy();
    // Nothing else is a first-level choice.
    expect(within(open).getAllByRole("button")).toHaveLength(3);

    // Stack is the stack builder it has always been.
    fireEvent.click(within(open).getByRole("button", { name: "Stack" }));
    expect(await screen.findByTestId("stack-builder")).toBeTruthy();
    setState("html,stock");
  });

  it("Code still opens the chooser with copy and blank", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "New effect" }));
    const open = await screen.findByRole("dialog", { name: "New effect" });
    fireEvent.click(within(open).getByRole("button", { name: "Code" }));
    const chooser = await screen.findByTestId("new-effect");
    expect(within(chooser).getByRole("heading", { name: "New from code" })).toBeTruthy();
    expect(chooser.textContent).toContain("Ink Drop");
    expect(screen.getByRole("button", { name: "Blank effect" })).toBeTruthy();
    // The path says one thing once: no second explanation of what it is.
    expect(chooser.textContent).not.toContain("The HTML path");
    expect(chooser.textContent).not.toContain("go back and use New effect");
  });

  it("starts from a copy, keeps its licence line, and saves under a new name", async () => {
    await mount();
    const chooser = await newEffect();
    // Built-ins are not offered: only the HTML effects are.
    expect(chooser.textContent).toContain("Ink Drop");
    expect(chooser.textContent).toContain("Wet Smear");
    expect(chooser.textContent).not.toContain("Solid");
    fireEvent.click(within(chooser).getByRole("button", { name: "Copy Ink Drop" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("File name") as HTMLInputElement;
    expect(field.value).toBe("ink-drop copy.html");
    expect(await source()).toContain("MIT licence");
    expect(await source()).toContain("<title>Ink Drop copy</title>");
    // Saving reads the file name, imports it, and the library shows the copy.
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // The library says the copy is there: the page does not repeat it as a pop-up (#168).
    expect(await screen.findByRole("button", { name: "Open Ink Drop copy" })).toBeTruthy();
  });

  it("starts blank from the minimal file and saves it as a new effect", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("File name") as HTMLInputElement;
    expect(field.value).toBe("my-effect.html");
    expect(await source()).toContain("<title>My effect</title>");
    expect(await source()).toContain("<canvas id=\"stage\"");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "Open My effect" })).toBeTruthy();
  });

  it("asks before replacing a file that exists", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("File name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "ink-drop.html" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // The import route's replace prompt, labelled so it is not the preset conflict.
    expect(await screen.findByText("file exists")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Replace" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await act(async () => undefined);
    expect(screen.queryByText("file exists")).toBeNull();
    // Nothing was written: the blank is still the file it was.
    expect(screen.getByLabelText("File name")).toBeTruthy();
  });

  it("writes a new file without replace, asks on the route's clash, then replaces", async () => {
    await mount();
    // Another window saved the name after this one read the list: the list does not have it,
    // and the import route refuses a write that did not ask to replace.
    setState("html,stock,import-clash");
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("File name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "race.html" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("file exists")).toBeTruthy();
    expect(imports.map((call) => call.replace)).toEqual([false]);
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    // The library says the effect is there: the page does not repeat it as a pop-up (#168).
    expect(await screen.findByRole("button", { name: "Open My effect" })).toBeTruthy();
    expect(imports.map((call) => call.replace)).toEqual([false, true]);
    expect(imports.at(-1)?.file_name).toBe("race.html");
    setState("html,stock");
  });

  it("says why a copy could not be read and stays in the chooser", async () => {
    await mount();
    setState("html,stock,source-fail");
    const chooser = await newEffect();
    fireEvent.click(within(chooser).getByRole("button", { name: "Copy Ink Drop" }));
    expect(await screen.findByText(/could not read the effect file/)).toBeTruthy();
    expect(screen.getByTestId("new-effect")).toBeTruthy();
    setState("html,stock");
  });

  it("marks the row busy while the copy's file is on its way", async () => {
    await mount();
    setState("html,stock,slow");
    const chooser = await newEffect();
    const row = within(chooser).getByRole("button", { name: "Copy Wet Smear" });
    fireEvent.click(row);
    await waitFor(() => expect(row.getAttribute("aria-busy")).toBe("true"));
    await screen.findByTestId("effect-code", {}, { timeout: 5000 });
    setState("html,stock");
  });

  // Last: it saves a new effect, and the demo keeps it for the rest of the file.
  it("saves the name as it was written, with the .html the folder needs", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    const field = screen.getByLabelText("File name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "Mia's glow" } });
    // The file the save writes is shown beside the box, before Save.
    expect(screen.getByText("Saved as mia-s-glow.html")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(imports.length).toBe(1));
    expect(imports[0]?.file_name).toBe("mia-s-glow.html");
  });
});
