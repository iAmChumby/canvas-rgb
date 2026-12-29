import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { getSnap, refreshAll } from "@/lib/store";
import { listenForWindowClose } from "@/lib/windowClose";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { editorContent, editorSource } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// Issue #720, against the demo backend: Save in the code editor keeps the values the
// Properties panel shows (Speed, Ink) as the effect's starting values, says which lights it
// plays on, and offers a Save that writes the file without playing it.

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

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);

async function openEditor() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Sample HTML" }));
  await screen.findByRole("heading", { name: "Sample HTML" });
  fireEvent.click(screen.getByRole("button", { name: "Edit code" }));
  await screen.findByTestId("effect-code");
  // The property controls appear with the first preview.
  await screen.findByText("Preview");
}

async function setSpeed(value: number) {
  const speed = await screen.findByLabelText("Speed value");
  fireEvent.focus(speed);
  fireEvent.change(speed, { target: { value: String(value) } });
  fireEvent.blur(speed);
}

async function setInk(hex: string) {
  fireEvent.click(await screen.findByRole("button", { name: "Ink" }));
  const field = await screen.findByLabelText("Ink hex value");
  fireEvent.change(field, { target: { value: hex } });
  fireEvent.keyDown(field, { key: "Enter" });
}

/** The values the saved effect starts from, read back from the daemon. */
async function effectProps() {
  let detail: Awaited<ReturnType<typeof api.effect>> | undefined;
  await act(async () => {
    detail = await api.effect("html:fixture-sample");
  });
  return detail!.props;
}

async function saveAndWait() {
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 4000 });
}

describe("saving an effect from the code editor", () => {
  it("keeps the Speed the user set as the effect's starting values", async () => {
    setState("html");
    await openEditor();
    await setSpeed(55);
    await saveAndWait();
    expect((await effectProps()).speed).toEqual({ type: "number", value: 55 });
  });

  it("keeps the Ink the user picked as the effect's starting values", async () => {
    setState("html");
    await openEditor();
    await setInk("#ff0000");
    await saveAndWait();
    expect((await effectProps()).ink).toEqual({ type: "color", value: "#ff0000" });
  });

  it("says what Save writes and reloads, and Save without playing leaves the lights alone", async () => {
    setState("html");
    // Another effect on the lights first, so a change would be visible.
    await act(async () => {
      await api.activateEffect("solid", { props: {}, preset: null });
      await refreshAll();
    });
    await openEditor();
    expect(screen.getByText("Save writes the file and does not start it on any group.")).toBeTruthy();
    await setSpeed(77);
    fireEvent.click(screen.getByRole("button", { name: "Save without playing" }));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 4000 });
    await act(async () => {
      await refreshAll();
    });
    // The lights still play Solid: the save did not put the effect on them.
    expect(getSnap().status?.active_effects?.[0]).toBe("solid");
    // The file and its values were saved all the same.
    expect((await effectProps()).speed).toEqual({ type: "number", value: 77 });
  });

  it("Save writes a new effect without starting it, and names the groups it reloads when it plays", async () => {
    setState("html");
    await act(async () => {
      await refreshAll();
    });
    // The sample plays on Case fans only; the other groups keep their own effects.
    await act(async () => {
      await api.activateEffect("html:fixture-sample", { props: {}, preset: null, groups: ["Case fans"] });
      await refreshAll();
    });
    const before = structuredClone(
      getSnap().scenes?.scenes.find((s) => s.id === getSnap().scenes?.active)?.groups ?? [],
    );
    await openEditor();
    expect(screen.getByText("Save writes the file and reloads it on Case fans.")).toBeTruthy();
    await setSpeed(88);
    const spy = vi.spyOn(api, "activateEffect");
    await saveAndWait();
    await waitFor(() =>
      expect(spy).toHaveBeenCalledWith("html:fixture-sample", {
        props: {},
        preset: null,
        groups: [before.find((g) => g.name === "Case fans")?.id],
      }),
    );
    // No press played the effect on another group.
    expect(spy.mock.calls.some(([, body]) => !body.groups || body.groups.length !== 1)).toBe(false);
    await act(async () => {
      await refreshAll();
    });
    const after = getSnap().scenes?.scenes.find((s) => s.id === getSnap().scenes?.active)?.groups ?? [];
    for (const name of ["Memory", "Graphics card", "Cooler and desk"]) {
      expect(after.find((g) => g.name === name)?.plays).toEqual(before.find((g) => g.name === name)?.plays);
    }
    // The playing group reloaded with the code the save wrote, and its values.
    expect(after.find((g) => g.name === "Case fans")?.plays).toEqual(
      expect.objectContaining({ type: "effect", effect: "html:fixture-sample" }),
    );
    expect((await effectProps()).speed).toEqual({ type: "number", value: 88 });
  });

  it("Save with nothing playing the effect writes the file and starts it on no group", async () => {
    setState("html");
    await act(async () => {
      await api.activateEffect("solid", { props: {}, preset: null });
      await refreshAll();
    });
    await openEditor();
    await setSpeed(66);
    const spy = vi.spyOn(api, "activateEffect");
    await saveAndWait();
    expect(spy).not.toHaveBeenCalled();
    await act(async () => {
      await refreshAll();
    });
    expect(getSnap().status?.active_effects?.[0]).toBe("solid");
    expect((await effectProps()).speed).toEqual({ type: "number", value: 66 });
  });

  it("Replace on the file-exists prompt keeps a Save without playing from playing", async () => {
    // Another window took the file name first, so the save meets the route's clash.
    setState("html,stock,import-clash");
    await act(async () => {
      await api.activateEffect("solid", { props: {}, preset: null });
      await refreshAll();
    });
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
    fireEvent.click(screen.getByRole("button", { name: "New effect" }));
    const menu = await screen.findByRole("dialog", { name: "New effect" });
    fireEvent.click(within(menu).getByRole("button", { name: "HTML effect" }));
    await screen.findByTestId("new-effect");
    fireEvent.click(screen.getByRole("button", { name: "Blank effect" }));
    await screen.findByTestId("effect-code");
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Race" } });
    fireEvent.click(screen.getByRole("button", { name: "Save without playing" }));
    expect(await screen.findByText("file exists")).toBeTruthy();
    expect((screen.getByLabelText("File name") as HTMLInputElement).value).toBe("race.html");
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    expect(await screen.findByRole("button", { name: "Race" })).toBeTruthy();
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 4000 });
    await act(async () => {
      await refreshAll();
    });
    // The lights still play Solid: Replace finished the save that was asked for.
    expect(getSnap().status?.active_effects?.[0]).toBe("solid");
    setState("html");
  });

  it("Revert keeps the code that reached the disk when only the values failed to save", async () => {
    setState("html");
    await openEditor();
    // The whole file, from the daemon: the editor only draws the lines in view.
    let before = "";
    await act(async () => {
      before = (await api.effectSource("html:fixture-sample")).source;
    });
    const content = await editorContent();
    content.focus();
    fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
    await act(async () => {
      fireEvent.paste(content, { clipboardData: { getData: () => `<!-- an edit -->\n${before}` } });
    });
    await waitFor(async () => expect(await editorSource()).toContain("an edit"));
    await setSpeed(41);
    vi.spyOn(api, "patchEffectDefaults").mockRejectedValueOnce(new Error("disk full"));
    fireEvent.click(screen.getByRole("button", { name: "Save without playing" }));
    expect(await screen.findByText(/Saved, but its values were not kept/)).toBeTruthy();
    // The file holds the edit now. Revert takes back the values, which were not kept, and
    // must leave the code as the disk has it.
    fireEvent.click(screen.getByRole("button", { name: "Revert" }));
    await act(async () => undefined);
    expect(await editorSource()).toContain("an edit");
  });
});

// #889: past the file write nothing is left to ask about, but "Save and play" is still on its
// way to the lights: a window close waits for it.
describe("closing the app's window during Save", () => {
  it("lets the window go only once the effect was started", async () => {
    setState("html");
    await act(async () => {
      await api.activateEffect("html:fixture-sample", { props: {}, preset: null, groups: ["Case fans"] });
      await refreshAll();
    });
    await openEditor();
    await setSpeed(33);
    let start: () => void = () => {};
    const held = new Promise<void>((r) => (start = r));
    const activate = api.activateEffect;
    vi.spyOn(api, "activateEffect").mockImplementation(async (...args) => {
      await held;
      return activate(...args);
    });
    const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => null);
    let ask: () => void = () => {};
    window.__TAURI__ = {
      core: { invoke },
      event: {
        listen: async (_event, handler) => {
          ask = () => handler({ payload: { ask: 1 } });
          return () => undefined;
        },
      },
    };
    await listenForWindowClose();
    delete window.__TAURI__; // The listener keeps the host; the editor stays on the demo backend.
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.activateEffect).toHaveBeenCalled());
    await act(async () => ask());
    expect(invoke).not.toHaveBeenCalled();
    await act(async () => start());
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("editor_close_answer", { ask: 1, held: false, again: false }),
    );
  });
});
