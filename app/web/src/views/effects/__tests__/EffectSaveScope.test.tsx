import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { getSnap, refreshAll } from "@/lib/store";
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

afterEach(cleanup);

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
  fireEvent.click(await screen.findByRole("button", { name: "Open Sample HTML" }));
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

  it("says Save plays on every group, and Save without playing leaves the lights alone", async () => {
    setState("html");
    // Another effect on the lights first, so a change would be visible.
    await act(async () => {
      await api.activateEffect("solid", { props: {}, preset: null });
      await refreshAll();
    });
    await openEditor();
    expect(screen.getByText("Save writes the file and plays it on every group of Gaming.")).toBeTruthy();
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
});
