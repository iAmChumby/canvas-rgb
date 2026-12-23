import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { refreshAll } from "@/lib/store";
import { waitForStackGuard, cleanupHistory } from "@/test/historyGuard";
import type { StacksResponse } from "@/proto/StacksResponse";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The stack builder against the demo backend (D95.5): the seeded Sunset glow, its layers, the
// preview PUTs, Try on the lights and Save. No daemon, no socket: the demo answers every route.

// The preview feed's own problem (a second stack socket, refused by the daemon) arrives through
// this subscription; the test drives it directly.
const feed = vi.hoisted(() => ({ listener: null as ((problem: string | null) => void) | null }));

vi.mock("@/lib/stackPreview", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/stackPreview")>();
  return {
    ...actual,
    onStackPreviewFeed: (listener: (problem: string | null) => void) => {
      feed.listener = listener;
      return () => {
        feed.listener = null;
      };
    },
  };
});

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

afterEach(() => {
  cleanupHistory();
});

type PreviewCall = { at: number; epoch: string; seq: number; applied: boolean; stack?: { layers: Array<{ id: string; opacity: number }> } };
type SaveCall = { at: number; id: string; layers: number };
type DraftCall = { method: string; epoch?: string | null; stack?: { id: string } };

const previewCalls = () => ((globalThis as { __stackPreview?: PreviewCall[] }).__stackPreview ??= []);
const saveCalls = () => ((globalThis as { __stackSaves?: SaveCall[] }).__stackSaves ??= []);
const draftCalls = () => ((globalThis as { __draft?: DraftCall[] }).__draft ??= []);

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

async function openBuilder() {
  const view = await renderEffects("?stack=Sunset%20glow&state=complete,stack");
  await screen.findByTestId("stack-builder");
  await screen.findByRole("heading", { name: "Sunset glow" });
  return view;
}

/** The rows of the layer list, top first. */
function layerNames(): string[] {
  return screen
    .getAllByRole("listitem")
    .map((row) => row.querySelector(".layer-name")?.textContent ?? "")
    .filter(Boolean);
}

describe("the stack builder", () => {
  it("opens the saved stack with its layers, top first", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toEqual(["Sparkles", "Heat", "Sunset"]));
    expect(screen.getByText("3 / 8")).toBeTruthy();
    // The strip carries the stack's name and its context.
    expect(screen.getByRole("heading", { name: "Sunset glow" })).toBeTruthy();
    expect(screen.getByText("Stack · 3 layers")).toBeTruthy();
  });

  it("adds a layer from the library, and the preview is sent after the change", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toHaveLength(3));
    previewCalls().length = 0;
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerNames()).toHaveLength(4));
    await waitFor(() => expect(previewCalls().some((call) => call.stack?.layers.length === 4)).toBe(true));
    const last = previewCalls().at(-1);
    expect(last?.applied).toBe(true);
    expect(last?.seq).toBeGreaterThan(0);
  });

  it("asks before leaving with unsaved changes", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toHaveLength(3));
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerNames()).toHaveLength(4));
    // The in-app leave goes through the guard the dirty effect registers.
    await waitForStackGuard();
    expect(screen.getByText("Unsaved")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
    const prompt = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
    expect(prompt).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog", { name: "Unsaved changes" })).toBeNull());
  });

  it("tries the stack on the lights and stops it", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toHaveLength(3));
    draftCalls().length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("On the lights");
    const put = draftCalls().find((call) => call.method === "PUT");
    expect(put?.stack?.id).toBe("stack:Sunset glow");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(screen.queryByText("On the lights")).toBeNull());
    // The Stop carries this page's epoch, so a page that lost the lights ends nothing (PR #100).
    const stop = draftCalls().find((call) => call.method === "DELETE");
    expect(stop?.epoch).toMatch(/^[0-9a-f]{16}$/);
  });

  it("says nothing ended when another page owns the draft", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("On the lights");
    const spy = vi.spyOn(api, "deleteDraft").mockResolvedValueOnce({
      active: true,
      props: {},
      lease_remaining_ms: 12_000,
      heartbeat_ms: 5_000,
      lease_ms: 15_000,
      applied: false,
    });
    try {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      await waitFor(() =>
        expect(screen.getByText(/Another window has the lights now/)).toBeTruthy(),
      );
    } finally {
      spy.mockRestore();
    }
  });

  it("saves the stack, then activates it", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toHaveLength(3));
    saveCalls().length = 0;
    // A layer change first, so the Save has something to write.
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerNames()).toHaveLength(4));
    fireEvent.click(screen.getByRole("button", { name: /^Save the stack/ }));
    await waitFor(() => expect(saveCalls()).toHaveLength(1));
    expect(saveCalls()[0]?.id).toBe("stack:Sunset glow");
    expect(saveCalls()[0]?.layers).toBe(4);
    await waitFor(() => expect(screen.queryByText("Unsaved")).toBeNull());
  });

  it("replaces a taken name in one write, and a failed write keeps the other stack", async () => {
    // What the saved stack holds before this test: the file's tests share one demo backend.
    const before = await api.stacks();
    const layersBefore = before.stacks.find((entry) => entry.id === "stack:Sunset glow")?.layers ?? null;
    // The stack list lands after the first Save, as when the name was taken by another window:
    // the client cannot refuse the name, the daemon's 409 does, and the Replace prompt appears
    // with the list now loaded.
    let release: ((value: StacksResponse) => void) | null = null;
    const listSpy = vi.spyOn(api, "stacks").mockImplementation(
      () =>
        new Promise<StacksResponse>((resolve) => {
          release = resolve;
        }),
    );
    const putSpy = vi.spyOn(api, "putStack");
    const deleteSpy = vi.spyOn(api, "deleteStack");
    try {
      await renderEffects("?stack=new&state=complete,stack");
      await screen.findByTestId("stack-builder");
      fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
      await waitFor(() => expect(layerNames()).toHaveLength(1));

      fireEvent.click(screen.getByRole("button", { name: /^Save the stack/ }));
      const naming = await screen.findByRole("dialog", { name: "Name the stack" });
      fireEvent.change(within(naming).getByRole("textbox", { name: "Stack name" }), {
        target: { value: "sunset glow" },
      });
      fireEvent.click(within(naming).getByRole("button", { name: "Save" }));
      const clash = await screen.findByRole("alert");
      expect(clash.textContent).toContain("Name exists");
      expect(clash.textContent).not.toContain("name exists");
      expect(clash.textContent).toContain("Replace it with this stack?");
      expect(clash.textContent).toContain("its presets and favorite stay");

      await act(async () => {
        release?.({
          stacks: [{ id: "stack:Sunset glow", name: "Sunset glow", layers: 3, html_layers: 0, missing: [] }],
        });
        await Promise.resolve();
      });

      // The write fails: nothing was deleted, the other stack is untouched, and the error shows.
      putSpy.mockRejectedValueOnce(new ApiFailure(500, "internal", "the store is read-only"));
      // Alt+R presses Replace, as a click does (#723, AK-25).
      expect(screen.getByRole("button", { name: "Replace" }).getAttribute("aria-keyshortcuts")).toBe("Alt+R");
      fireEvent.keyDown(window, { key: "r", altKey: true });
      await waitFor(() => expect(screen.getByText(/could not write its saved stacks/)).toBeTruthy());
      // The daemon's own sentence (with the store's file name) stays behind Copy error.
      expect(screen.queryByText(/read-only/)).toBeNull();
      expect(deleteSpy).not.toHaveBeenCalled();
      expect(putSpy.mock.calls.at(-1)?.[0]).toBe("stack:Sunset glow");
      listSpy.mockRestore();
      const still = await api.stacks();
      expect(still.stacks.find((entry) => entry.id === "stack:Sunset glow")?.layers).toBe(layersBefore);
    } finally {
      listSpy.mockRestore();
      putSpy.mockRestore();
      deleteSpy.mockRestore();
    }
  });

  it("sends 400 ms after a lone change", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    // The first draft's own send has to be recorded before the clock is faked and the list cleared.
    await waitFor(() => expect(previewCalls().length).toBeGreaterThan(0));
    previewCalls().length = 0;
    vi.useFakeTimers();
    try {
      const toggle = () => screen.getByRole("button", { name: /(Hide|Show) Sparkles/ });
      // A quiet spell first, so the change is alone and no max wait is due.
      await act(async () => {
        vi.advanceTimersByTime(2_000);
        await Promise.resolve();
      });
      act(() => {
        fireEvent.click(toggle());
      });
      // Nothing at t=349: the change waits 400 ms after itself.
      await act(async () => {
        vi.advanceTimersByTime(349);
        await Promise.resolve();
      });
      expect(previewCalls()).toHaveLength(0);
      await act(async () => {
        vi.advanceTimersByTime(101);
        await Promise.resolve();
      });
      expect(previewCalls()).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  /** Changes every `step` ms: every send before the last change is at most ~420 ms after the one
   *  before it, which is what a drag looks like to the daemon (D95.4.4). */
  async function drag(step: number) {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    await waitFor(() => expect(previewCalls().length).toBeGreaterThan(0));
    previewCalls().length = 0;
    vi.useFakeTimers();
    try {
      const start = Date.now();
      const toggle = () => screen.getByRole("button", { name: /(Hide|Show) Sparkles/ });
      const changes = 4;
      for (let i = 0; i < changes; i++) {
        act(() => {
          fireEvent.click(toggle());
        });
        await act(async () => {
          vi.advanceTimersByTime(step);
          await Promise.resolve();
        });
      }
      // The send the last change asks for is still to come.
      await act(async () => {
        vi.advanceTimersByTime(420);
        await Promise.resolve();
      });
      const lastChange = (changes - 1) * step;
      const inDrag = previewCalls()
        .map((call) => call.at - start)
        .filter((at) => at <= lastChange);
      expect(inDrag.length).toBeGreaterThanOrEqual(2);
      for (let i = 1; i < inDrag.length; i++) {
        expect(inDrag[i]! - inDrag[i - 1]!).toBeLessThanOrEqual(420);
      }
    } finally {
      vi.useRealTimers();
    }
  }

  it("sends every 400 ms while the stack changes every 300 ms", async () => {
    await drag(300);
  });

  it("sends every 400 ms while the stack changes every 390 ms", async () => {
    await drag(390);
  });

  it("sends every 400 ms while changes keep coming", async () => {
    // The fake clock goes in before the builder opens, so the editor and this test read the
    // same clock (#170). The old test faked the clock after the first preview had been sent:
    // the editor's "last send" was then a wall-clock reading and the drag's first send came
    // 400 ms after it minus the wall-clock gap between that send and the fake clock's
    // install, so the verdict depended on how long the machine took.
    vi.useFakeTimers();
    try {
      // The demo's calls are a global list, and the tests before this one left theirs in it.
      previewCalls().length = 0;
      const opening = renderEffects("?stack=Sunset%20glow&state=complete,stack");
      // The builder's own load waits on timers, and so does every request the demo answers:
      // the fake clock drives them all. The builder is open when its rows are on the screen
      // and its first preview has been sent.
      for (let step = 0; step < 400; step++) {
        const rows = screen.queryAllByRole("button", { name: /(Hide|Show) Sparkles/ });
        if (rows.length > 0 && previewCalls().length > 0) break;
        await act(async () => {
          await vi.advanceTimersByTimeAsync(5);
        });
      }
      await opening;
      expect(screen.getByTestId("stack-builder")).toBeTruthy();
      expect(previewCalls().length).toBeGreaterThan(0);
      // The last send before the drag is the baseline: a drag waits 400 ms after the last send
      // (D95.4.4), so that is what the drag's sends are measured from. It is on the fake clock.
      const baseline = previewCalls().at(-1)!.at;
      previewCalls().length = 0;
      const toggle = () => screen.getByRole("button", { name: /(Hide|Show) Sparkles/ });
      for (let at = 0; at < 900; at += 100) {
        act(() => {
          fireEvent.click(toggle());
        });
        await act(async () => {
          vi.advanceTimersByTime(100);
          await Promise.resolve();
        });
      }
      const sent = previewCalls().map((call) => call.at - baseline);
      expect(sent.length).toBeGreaterThanOrEqual(2);
      // One send about every 400 ms of the drag, not one per change and not one only at the end.
      expect(sent[0]).toBeGreaterThanOrEqual(350);
      expect(sent[0]).toBeLessThanOrEqual(550);
      const gap = sent[1]! - sent[0]!;
      expect(gap).toBeGreaterThanOrEqual(350);
      expect(gap).toBeLessThanOrEqual(500);
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not resend a preview the daemon answered applied: false", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    const spy = vi.spyOn(api, "putStackPreview").mockResolvedValueOnce({
      applied: false,
      epoch: "0000000000000000",
      seq: 0,
      layers: [],
      running: false,
    });
    try {
      vi.useFakeTimers();
      act(() => {
        fireEvent.click(screen.getByRole("button", { name: /(Hide|Show) Sparkles/ }));
      });
      await act(async () => {
        vi.advanceTimersByTime(500);
        await Promise.resolve();
      });
      expect(spy).toHaveBeenCalledTimes(1);
      // The superseded answer is the end of that change: no retry and no resend.
      await act(async () => {
        vi.advanceTimersByTime(5_000);
        await Promise.resolve();
      });
      expect(spy).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
      spy.mockRestore();
    }
  });

  it("shows the daemon's validation answer for a refused Try or preview", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    const draftSpy = vi.spyOn(api, "putDraft").mockRejectedValueOnce(
      new ApiFailure(422, "validation", "a stack holds at most 2 HTML layers"),
    );
    try {
      fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
      await waitFor(() =>
        expect(screen.getByText(/Try on the lights failed: a stack holds at most 2 HTML layers/)).toBeTruthy(),
      );
    } finally {
      draftSpy.mockRestore();
    }
    const previewSpy = vi.spyOn(api, "putStackPreview").mockRejectedValueOnce(
      new ApiFailure(422, "validation", "layer l1: opacity must be 0..=100"),
    );
    try {
      fireEvent.click(screen.getByRole("button", { name: /(Hide|Show) Sparkles/ }));
      await waitFor(() =>
        expect(screen.getByText(/The preview stopped: layer l1: opacity must be 0..=100/)).toBeTruthy(),
      );
    } finally {
      previewSpy.mockRestore();
    }
  });

  it("opens the builder from a stack's tile in the library", async () => {
    await renderEffects("?state=complete,stack");
    const card = await screen.findByRole("button", { name: "Sunset glow, edit stack" });
    fireEvent.click(card);
    await screen.findByTestId("stack-builder");
    await screen.findByRole("heading", { name: "Sunset glow" });
  });

  it("opens a new stack from the header's New effect key, through its menu", async () => {
    await renderEffects("?state=complete,stack");
    fireEvent.click(await screen.findByRole("button", { name: "New effect" }));
    // The menu is the first level now: Stack, Pattern, Code.
    const menu = await screen.findByRole("dialog", { name: "New effect" });
    fireEvent.click(within(menu).getByRole("button", { name: "Stack" }));
    await screen.findByTestId("stack-builder");
    expect(screen.getByRole("heading", { name: "New stack" })).toBeTruthy();
    // There is no one-item menu any more, and the code ways live behind Code.
    expect(document.querySelector(".eff-new-menu")).toBeNull();
    expect(screen.queryByText("Blank HTML file")).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy an effect…" })).toBeNull();
  });

  it("starts a new stack empty, with Save and Try held back", async () => {
    await renderEffects("?stack=new&state=complete,stack");
    await screen.findByTestId("stack-builder");
    expect(screen.getByText("Nothing to show yet")).toBeTruthy();
    expect(screen.getByText("No layers yet. Pick an effect from the library, or start with a stack: a set of effect layers that play together.")).toBeTruthy();
    expect(screen.queryByText(/painted first/)).toBeNull();
    expect(document.querySelector(".rd-layers-empty ul")).toBeNull();
    const save = screen.getByRole("button", { name: /^Save the stack/ });
    expect(save).toHaveProperty("disabled", true);
    const tryOn = screen.getByRole("button", { name: "Try on the lights" });
    expect(tryOn).toHaveProperty("disabled", true);
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerNames()).toHaveLength(1));
  });

  it("changes the picked layer's opacity, and the preview carries it", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    const row = screen.getAllByText("Sparkles")[0]?.closest("li");
    expect(row).not.toBeNull();
    if (row) fireEvent.click(row);
    previewCalls().length = 0;
    const slider = screen.getByRole("slider", { name: "Opacity" });
    fireEvent.keyDown(slider, { key: "ArrowLeft" });
    // The PUT that carries the new value, not a preview that was already on its way.
    await waitFor(() => {
      const sparkles = previewCalls().at(-1)?.stack?.layers.find((layer) => layer.id === "l3");
      expect(sparkles?.opacity).toBeLessThan(80);
    });
  });

  it("keeps Undo and Redo in the builder header, beside Revert and Save (#797)", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    for (const name of ["Undo the last change", "Redo the change that was undone"]) {
      const key = screen.getByRole("button", { name });
      expect(key.closest(".rd-actions")?.querySelector("[data-bar-primary]")).toBeTruthy();
      // Never sent to the overflow: a phone keeps them in the bar.
      expect(key.closest(".rd-secondary, .rd-overflow")).toBeNull();
    }
  });

  it("names what the Undo and Redo keys will do (#737)", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    const row = screen.getAllByText("Sparkles")[0]?.closest("li");
    if (row) fireEvent.click(row);
    fireEvent.keyDown(screen.getByRole("slider", { name: "Opacity" }), { key: "ArrowLeft" });
    fireEvent.click(await screen.findByRole("button", { name: "Undo opacity of Sparkles" }));
    expect(await screen.findByRole("button", { name: "Redo opacity of Sparkles" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Delete Sparkles" }));
    expect(await screen.findByRole("button", { name: "Undo delete Sparkles" })).toBeTruthy();
  });

  it("tries the last preview once more after a transport error", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    await waitFor(() => expect(previewCalls().length).toBeGreaterThan(0));
    const spy = vi.spyOn(api, "putStackPreview").mockRejectedValueOnce(new TypeError("fetch failed"));
    vi.useFakeTimers();
    try {
      act(() => {
        fireEvent.click(screen.getByRole("button", { name: /(Hide|Show) Sparkles/ }));
      });
      await act(async () => {
        vi.advanceTimersByTime(420);
        await Promise.resolve();
      });
      expect(spy).toHaveBeenCalledTimes(1);
      // The failed change is asked once more 400 ms later, and not a third time.
      await act(async () => {
        vi.advanceTimersByTime(400);
        await Promise.resolve();
      });
      expect(spy).toHaveBeenCalledTimes(2);
      await act(async () => {
        vi.advanceTimersByTime(5_000);
        await Promise.resolve();
      });
      expect(spy).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
      spy.mockRestore();
    }
  });

  it("says why the preview feed is not showing", async () => {
    await openBuilder();
    await waitFor(() => expect(layerNames()).toContain("Sparkles"));
    act(() => feed.listener?.("another stack preview is open; close it first"));
    expect(
      screen.getByText(/The preview is not showing: another stack preview is open; close it first/),
    ).toBeTruthy();
  });

  it("keeps the saved stack's name in the URL after the first save", async () => {
    await renderEffects("?stack=new&state=complete,stack");
    await screen.findByTestId("stack-builder");
    fireEvent.click(await screen.findByRole("button", { name: "Add Solid" }));
    await waitFor(() => expect(layerNames()).toHaveLength(1));

    fireEvent.click(screen.getByRole("button", { name: /^Save the stack/ }));
    const naming = await screen.findByRole("dialog", { name: "Name the stack" });
    fireEvent.change(within(naming).getByRole("textbox", { name: "Stack name" }), {
      target: { value: "Probe glow" },
    });
    fireEvent.click(within(naming).getByRole("button", { name: "Save" }));
    // The guard entry is dropped after the save, and the entry the builder lands on takes the
    // name: a reload of the URL it sits on opens the saved stack, not a blank one.
    await waitFor(() => expect(window.location.search).toContain("stack=Probe%20glow"));
    expect(window.location.search).not.toContain("stack=new");

    cleanup();
    await renderEffects(`?stack=${encodeURIComponent("Probe glow")}&state=complete,stack`);
    await screen.findByTestId("stack-builder");
    await screen.findByRole("heading", { name: "Probe glow" });
    await waitFor(() => expect(layerNames()).toHaveLength(1));
  });
});
