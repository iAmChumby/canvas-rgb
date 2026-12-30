import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { refreshAll } from "@/lib/store";
import { editorSource } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// New effect: the menu's three first-level choices, and the code path behind "HTML effect" (D2.3)
// against the demo backend. `?state=html,stock` puts the sample user effect and the three stock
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
  await screen.findByRole("button", { name: "Solid" });
}

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);

/** The New effect menu, open. */
const menu = async () => {
  fireEvent.click(screen.getByRole("button", { name: "New effect" }));
  return screen.findByRole("dialog", { name: "New effect" });
};

/** The HTML effect path: New effect, then HTML effect. */
const newEffect = async () => {
  const open = await menu();
  fireEvent.click(within(open).getByRole("button", { name: "HTML effect" }));
  return screen.findByTestId("new-effect");
};

describe("a new effect", () => {
  it("New effect opens a menu with Stack, Pattern and HTML effect", async () => {
    await mount();
    const open = await menu();
    expect(within(open).getByRole("button", { name: "Stack" })).toBeTruthy();
    expect(within(open).getByRole("button", { name: "Pattern" })).toBeTruthy();
    expect(within(open).getByRole("button", { name: "HTML effect" })).toBeTruthy();
    // Nothing else is a first-level choice.
    expect(within(open).getAllByRole("button")).toHaveLength(3);

    // Stack is the stack builder it has always been.
    fireEvent.click(within(open).getByRole("button", { name: "Stack" }));
    expect(await screen.findByTestId("stack-builder")).toBeTruthy();
    setState("html,stock");
  });

  it("HTML effect still opens the chooser with copy and blank", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "New effect" }));
    const open = await screen.findByRole("dialog", { name: "New effect" });
    fireEvent.click(within(open).getByRole("button", { name: "HTML effect" }));
    const chooser = await screen.findByTestId("new-effect");
    expect(within(chooser).getByRole("heading", { name: "New HTML effect" })).toBeTruthy();
    expect(chooser.textContent).toContain("Ink Drop");
    expect(screen.getByRole("button", { name: "Blank effect" })).toBeTruthy();
    // The path says one thing once: no second explanation of what it is.
    expect(chooser.textContent).not.toContain("The HTML path");
    expect(chooser.textContent).not.toContain("go back and use New effect");
  });

  it("starts from a copy of the shipped file, and saves under a new name", async () => {
    await mount();
    const chooser = await newEffect();
    // Built-ins are not offered: only the HTML effects are.
    expect(chooser.textContent).toContain("Ink Drop");
    expect(chooser.textContent).toContain("Wet Smear");
    expect(chooser.textContent).not.toContain("Solid");
    fireEvent.click(within(chooser).getByRole("button", { name: "Copy Ink Drop" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    expect(field.value).toBe("Ink Drop copy");
    expect(screen.getByText("ink-drop-copy.html")).toBeTruthy();
    // The copy is the shipped Ink Drop file itself (#929): its own properties ride along.
    expect(await source()).toContain('property="water"');
    expect(await source()).toContain("<title>Ink Drop copy</title>");
    // Saving reads the file name, imports it, and the library shows the copy.
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // The library says the copy is there: the page does not repeat it as a pop-up (#168).
    expect(await screen.findByRole("button", { name: "Ink Drop copy" })).toBeTruthy();
  });

  it("starts blank from the minimal file and saves it as a new effect", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    expect(field.value).toBe("My effect");
    expect(screen.getByText("my-effect.html")).toBeTruthy();
    expect(await source()).toContain("<title>My effect</title>");
    expect(await source()).toContain("<canvas id=\"stage\"");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "My effect" })).toBeTruthy();
  });

  it("Escape in the untouched name field closes without asking to save (#928)", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name");
    field.focus();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(screen.queryByRole("alertdialog", { name: "Unsaved changes" })).toBeNull();
    expect(screen.queryByTestId("effect-code")).toBeNull();
  });

  it("Escape in the name field after typing asks, and Keep editing keeps the typed name (#928)", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "Half typed" } });
    fireEvent.keyDown(field, { key: "Escape" });
    expect(await screen.findByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Half typed");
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
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "Race" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // The import route's replace prompt, labelled so it is not the preset conflict, and the
    // file name is editable there for the name another window took.
    expect(await screen.findByText("file exists")).toBeTruthy();
    expect((screen.getByLabelText("File name") as HTMLInputElement).value).toBe("race.html");
    expect(imports.map((call) => call.replace)).toEqual([false]);
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    // The second write asks to replace. Wait for it: the editor already shows the name, so a
    // wait on the name alone can return before Replace has sent anything.
    await waitFor(() => expect(imports.map((call) => call.replace)).toEqual([false, true]));
    // The library says the effect is there: the page does not repeat it as a pop-up (#168).
    expect((await screen.findAllByRole("button", { name: "Race" })).length).toBeGreaterThan(0);
    expect(imports.at(-1)?.file_name).toBe("race.html");
    setState("html,stock");
  });

  it("typing a name and leaving the field does not save the effect", async () => {
    await mount();
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "Unconfirmed" } });
    fireEvent.blur(field);

    // The person has not pressed Save: the editor stays open and nothing is written.
    expect(screen.getByTestId("effect-code")).toBeTruthy();
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(imports).toHaveLength(0);
  });

  it("Cancel on the file-exists prompt writes nothing, even after typing there", async () => {
    await mount();
    setState("html,stock,import-clash");
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Race" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("file exists");
    expect(imports.map((call) => call.replace)).toEqual([false]);

    const file = screen.getByLabelText("File name");
    fireEvent.change(file, { target: { value: "race.html" } });
    // The browser moves the focus on mousedown, before the click lands: the field blurs first.
    fireEvent.blur(file);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByText(/^file exists$/i)).toBeNull());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(imports.map((call) => call.replace)).toEqual([false]);
    setState("html,stock");
  });

  it("says why a copy could not be read and stays in the chooser", async () => {
    await mount();
    setState("html,stock,source-fail");
    const chooser = await newEffect();
    fireEvent.click(within(chooser).getByRole("button", { name: "Copy Ink Drop" }));
    expect(await screen.findByText(/The file for ink-drop could not be read/)).toBeTruthy();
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

  it("picks Particles from the templates and opens the editor without saving anything (#1161)", async () => {
    await mount();
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    const chooser = await newEffect();
    fireEvent.click(within(chooser).getByRole("button", { name: /Particles/ }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    expect(field.value).toBe("Particles");
    const code = await source();
    expect(code).toContain("<title>Particles</title>");
    expect(code).toContain("SPDX-License-Identifier: Apache-2.0");
    expect(code).not.toMatch(/ctx\.(rotate|scale|translate)\s*\(/);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(imports).toHaveLength(0);
  });

  // Last: saving a second effect titled "Ink Drop" would leave two "Copy Ink Drop" rows
  // for the chooser tests above, which look the original up by that name.
  it("shows a free file name and saves without asking when the plain one is taken", async () => {
    await mount();
    await newEffect();
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    const field = screen.getByLabelText("Name") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "Ink Drop" } });
    // The plain file name is taken, so the read-only file name underneath is the free one.
    expect(screen.getByText("ink-drop 2.html")).toBeTruthy();
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull());
    expect(screen.queryByText(/^file exists$/i)).toBeNull();
    expect(imports.at(-1)?.file_name).toBe("ink-drop 2.html");
    expect(imports.at(-1)?.replace).toBe(false);
  });
});
