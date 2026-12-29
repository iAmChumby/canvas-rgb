import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { refreshAll } from "@/lib/store";
import { cleanupHistory } from "@/test/historyGuard";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// B14 regressions for the stack builder: the save names what happened to the lights, Revert is
// undoable, a delete names itself in Undo, the preview's failure is an error with a retry, a
// preview taken by another window says so, one Save only, and the picture can be paused.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?stack=Sunset%20glow&state=stack");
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

afterEach(async () => {
  cleanupHistory();
  vi.restoreAllMocks();
  await new Promise((resolve) => setTimeout(resolve, 0));
});

type SaveCall = { at: number; id: string; layers: number };
const saveCalls = () => ((globalThis as { __stackSaves?: SaveCall[] }).__stackSaves ??= []);
type PreviewCall = { at: number; applied: boolean };
const previewCalls = () => ((globalThis as { __stackPreview?: PreviewCall[] }).__stackPreview ??= []);

beforeEach(() => {
  // The demo records into these lists only once they exist, so make them before the first send.
  previewCalls();
  saveCalls();
});

async function renderEffects(query: string) {
  window.history.replaceState({}, "", `/effects/${query}`);
  await refreshAll();
  return render(
    <>
      <NotifyHost />
      <StripSlotsProvider>
        <div className="strip-slots">
          <StripSlot kind="title" />
          <StripSlot kind="actions" />
        </div>
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
}

async function openBuilder(query = "?stack=Sunset%20glow&state=complete,stack") {
  const view = await renderEffects(query);
  await screen.findByTestId("stack-builder");
  await screen.findByRole("heading", { name: /Sunset glow|New stack/ });
  await waitFor(() => expect(document.querySelectorAll(".layer-row").length).toBeGreaterThan(0));
  return view;
}

const layerRows = () => document.querySelectorAll(".layer-row").length;

describe("the stack builder after the audit (B14)", () => {
  it("a Save of a stack no group plays starts it nowhere, and gives the lights back from a try", async () => {
    await openBuilder();
    const before = layerRows();
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerRows()).toBe(before + 1));
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByRole("button", { name: "Stop" });
    const start = vi.spyOn(api, "activateEffect");
    const stop = vi.spyOn(api, "deleteDraft");
    const save = screen.getByRole("button", { name: /^Save the stack/ });
    expect(save.getAttribute("data-tip")).toBe("Save the stack");
    fireEvent.click(save);
    expect(await screen.findByText("Sunset glow is saved. No group plays it yet.")).toBeTruthy();
    expect(start).not.toHaveBeenCalled();
    expect(stop).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Preview only — nothing is on the lights.")).toBeTruthy();
  });

  it("says a Save put the stack on its groups, in the toast and in the stage foot", async () => {
    // It plays on one group of four: a Save reloads it there and on no other (#1211's fault in stacks).
    await act(async () => {
      await api.activateEffect("stack:Sunset glow", { props: {}, preset: null, groups: ["g-case"] });
    });
    await openBuilder();
    const start = vi.spyOn(api, "activateEffect");
    const before = layerRows();
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerRows()).toBe(before + 1));
    saveCalls().length = 0;
    fireEvent.click(screen.getByRole("button", { name: /^Save the stack/ }));
    await waitFor(() => expect(saveCalls()).toHaveLength(1));
    // The toast names the outcome the person cares about, not only the write.
    expect(await screen.findByText("Sunset glow is saved and running on Case fans")).toBeTruthy();
    expect(start).toHaveBeenCalledTimes(1);
    expect(start).toHaveBeenCalledWith("stack:Sunset glow", { props: {}, preset: null, groups: ["g-case"] });
    // And the foot no longer says the opposite.
    await waitFor(() => expect(screen.getByText("On the lights: Sunset glow.")).toBeTruthy());
    expect(screen.queryByText("Preview only — nothing is on the lights.")).toBeNull();
    // The Save key says what it will do to the lights.
    expect(screen.getByRole("button", { name: /^Save the stack/ }).getAttribute("data-tip")).toBe(
      "Save the stack and reload it on Case fans",
    );
  });

  it("brings the discarded draft back with Undo after Revert", async () => {
    await openBuilder();
    const before = layerRows();
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerRows()).toBe(before + 1));
    fireEvent.click(screen.getByRole("button", { name: "Revert" }));
    await waitFor(() => expect(layerRows()).toBe(before));
    // Revert threw away the unsaved layer; it is a step, so Undo brings it back.
    act(() => void fireEvent.keyDown(document.body, { key: "z", ctrlKey: true }));
    await waitFor(() => expect(layerRows()).toBe(before + 1));
  });

  it("names the deleted layer in the Undo key, and Ctrl+Z brings it back", async () => {
    await openBuilder();
    const before = layerRows();
    fireEvent.click(screen.getByText("Heat"));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Heat" }));
    await waitFor(() => expect(layerRows()).toBe(before - 1));
    // The deletion is named where it happened (the toast) and on the stage's Undo key.
    expect(await screen.findByText("Layer Heat deleted")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo delete Heat" })).toBeTruthy();
    act(() => void fireEvent.keyDown(document.body, { key: "z", ctrlKey: true }));
    await waitFor(() => expect(layerRows()).toBe(before));
  });

  it("names the layer deleted from the Inspector's trash key too, and its toast Undo puts it back", async () => {
    await openBuilder();
    const before = layerRows();
    fireEvent.click(screen.getByText("Heat"));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Heat" }));
    await waitFor(() => expect(layerRows()).toBe(before - 1));
    expect(await screen.findByText("Layer Heat deleted")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo delete Heat" })).toBeTruthy();
    // The toast's Undo re-inserts the layer as a new step; the count comes back once.
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(layerRows()).toBe(before));
  });

  it("puts a deleted layer back when a layer added since took its id (#912)", async () => {
    await openBuilder();
    const before = layerRows();
    fireEvent.click(screen.getByText("Heat"));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Heat" }));
    const undo = await screen.findByRole("button", { name: "Undo" });
    fireEvent.click(screen.getByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerRows()).toBe(before));
    fireEvent.click(undo);
    await waitFor(() => expect(layerRows()).toBe(before + 1));
    expect(screen.getAllByText("Heat").length).toBeGreaterThan(0);
  });

  it("does not put a deleted layer back into a stack that filled up since (#912)", async () => {
    await openBuilder();
    fireEvent.click(screen.getByText("Heat"));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Heat" }));
    const undo = await screen.findByRole("button", { name: "Undo" });
    while (layerRows() < 8) {
      const rows = layerRows();
      fireEvent.click(screen.getByRole("button", { name: "Add Solid" }));
      await waitFor(() => expect(layerRows()).toBe(rows + 1));
    }
    fireEvent.click(undo);
    expect(await screen.findByText("Layer Heat was not put back: A stack holds 8 layers. Remove one first.")).toBeTruthy();
    expect(layerRows()).toBe(8);
  });

  it("keeps one Save on the screen while a draft runs", async () => {
    await openBuilder();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("On the lights")).toBeTruthy();
    // The header's Save is the only one; the draft foot keeps Stop.
    expect(screen.queryAllByRole("button", { name: "Save" })).toHaveLength(0);
    expect(screen.getByRole("button", { name: /^Save the stack/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(screen.queryByText("On the lights")).toBeNull());
  });

  it("draws a stopped preview as an error, with a key that sends it again", async () => {
    await openBuilder();
    const send = vi.spyOn(api, "putStackPreview").mockRejectedValueOnce(
      new ApiFailure(422, "validation", "layer l1: opacity must be 0..=100"),
    );
    fireEvent.click(screen.getByRole("button", { name: /(Hide|Show) Sparkles/ }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    const line = await screen.findByText(/The preview stopped:/);
    // The failure is not the ordinary grey note.
    const box = line.closest(".error-line");
    expect(box).toBeTruthy();
    expect(box?.classList.contains("note")).toBe(false);
    // The sentence names a step the key beside it performs.
    fireEvent.click(screen.getByRole("button", { name: "Try the preview again" }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
  });

  it("says when another window took the preview, and takes it back", async () => {
    await openBuilder();
    const send = vi.spyOn(api, "putStackPreview").mockResolvedValueOnce({
      applied: false,
      epoch: "0123456789abcdef",
      seq: 99,
      layers: [],
      running: false,
    });
    fireEvent.click(screen.getByRole("button", { name: /(Hide|Show) Sparkles/ }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    expect(
      await screen.findByText("This preview stopped following your changes; another window has it."),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Take the preview back" }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    expect(screen.queryByText(/another window has it/)).toBeNull();
  });

  it("defines a stack at first use, on the empty stage", async () => {
    await renderEffects("?stack=new&state=complete,stack");
    await screen.findByTestId("stack-builder");
    expect(screen.getByText("A stack is a set of effect layers that play together.")).toBeTruthy();
    expect(
      document.querySelector(".rd-stacks-context")?.getAttribute("data-tip"),
    ).toBe("A stack is a set of effect layers that play together.");
  });

  it("has a key that pauses and plays the preview", async () => {
    await openBuilder();
    fireEvent.click(screen.getByRole("button", { name: "Pause preview" }));
    expect(screen.getByRole("button", { name: "Play preview" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Play preview" }));
    expect(screen.getByRole("button", { name: "Pause preview" })).toBeTruthy();
  });
});

