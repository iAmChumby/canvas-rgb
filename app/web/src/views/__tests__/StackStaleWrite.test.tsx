import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { cleanupHistory } from "@/test/historyGuard";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { dismissNotifications, NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE } from "@/lib/staleWrite";
import { refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { Stack } from "@/proto/Stack";

// #473, the stack builder's half: Save names the revision the stack was read at, adopts the one
// the answer carries, and a stale 409 says another window changed it and takes the daemon's stack
// as the base while the draft stays. A taken name still asks to replace, as it always did.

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
  vi.restoreAllMocks();
  // A message outlives the page it came from; the next test would find its words twice.
  act(() => dismissNotifications());
});

function layerNames(): string[] {
  return screen
    .getAllByRole("listitem")
    .map((row) => row.querySelector(".layer-name")?.textContent ?? "")
    .filter(Boolean);
}

/** The builder on the demo's Sunset glow stack. Save works on it unchanged: the key writes. */
async function openBuilder() {
  window.history.replaceState({}, "", "/effects/?stack=Sunset%20glow&state=complete,stack");
  await refreshAll();
  render(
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
  await screen.findByTestId("stack-builder");
  await waitFor(() => expect(layerNames().length).toBeGreaterThan(0));
}

const saveKey = () => screen.getByRole("button", { name: /^Save the stack/ });

/** The daemon's own answer for a stack another window saved: its layers differ from the draft's. */
function savedElsewhere(layers: Stack["layers"], rev: number): Stack {
  const first = layers[0];
  const changed = first
    ? [{ ...first, opacity: first.opacity === 100 ? 90 : 100 }, ...layers.slice(1)]
    : layers;
  return { id: "stack:Sunset glow", rev, layers: changed };
}

describe("the stack builder and a document another window saved (#473)", () => {
  it("names the revision it read, and the one the save answers with", async () => {
    await openBuilder();
    const read = await api.stack("Sunset glow");
    const write = vi.spyOn(api, "putStack");

    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    // The stack was read at this revision: the save names it, so a change since is refused.
    expect(write.mock.calls[0]?.[2]).toBe(read.stack.rev);

    // The answer carries the next revision, and the next save names that one.
    const answered = await api.stack("Sunset glow");
    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(write.mock.calls[1]?.[2]).toBe(answered.stack.rev);
  });

  it("says another window changed it, takes the daemon's stack and keeps the draft", async () => {
    await openBuilder();
    const read = await api.stack("Sunset glow");
    const theirs = savedElsewhere(read.stack.layers, 42);
    const before = layerNames();
    const write = vi
      .spyOn(api, "putStack")
      .mockRejectedValueOnce(
        new ApiFailure(409, "stale", "the stack changed in another window", undefined, undefined, {
          error: "stale",
          message: "the stack changed in another window",
          current: theirs,
        }),
      );

    fireEvent.click(saveKey());
    // The page says what happened, in the toast the scenes and presets use.
    expect(await screen.findByText(`${CONFLICT_MESSAGE}. Press Try again to save yours over it.`)).toBeTruthy();
    expect([...document.querySelectorAll(".notify-body")].filter((n) => n.textContent?.includes(CONFLICT_MESSAGE))).toEqual([]);
    // Nothing painted is lost: the draft still holds its layers, and it is still marked unsaved.
    expect(layerNames()).toEqual(before);
    expect(screen.getByText("Unsaved")).toBeTruthy();

    // The daemon's stack is the base the next save names, so it lands on top of the winner.
    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
    expect(write.mock.calls[1]?.[2]).toBe(42);
  });

  it("still asks to replace a taken name, and never calls it a stale write", async () => {
    await openBuilder();
    vi.spyOn(api, "putStack").mockRejectedValueOnce(
      new ApiFailure(409, "conflict", "Sunset glow is already another stack's name, ignoring case"),
    );

    fireEvent.click(saveKey());

    expect(await screen.findByText(/already exists\. Replace it with this stack\?/)).toBeTruthy();
    expect(screen.queryByText(CONFLICT_MESSAGE)).toBeNull();
  });
});

// #473: an edit made while the write is out stays in the draft, unsaved.
describe("editing the stack while its save is out", () => {
  it.each(["the Save key", "Save and leave"])("keeps the later edit after %s", async (how) => {
    await openBuilder();
    const real = api.putStack;
    let go!: () => void;
    const gate = new Promise<void>((resolve) => (go = resolve));
    const write = vi.spyOn(api, "putStack").mockImplementationOnce(async (...args) => {
      await gate;
      return real(...args);
    });
    const before = layerNames();
    if (how === "the Save key") fireEvent.click(saveKey());
    else {
      // Something to lose, so that leaving asks.
      fireEvent.click(screen.getByRole("button", { name: /^Duplicate/ }));
      await waitFor(() => expect(layerNames().length).toBe(before.length + 1));
      fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
      const dialog = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
      fireEvent.click(within(dialog).getByRole("button", { name: /^Save/ }));
    }
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    const sent = layerNames();
    fireEvent.click(screen.getByRole("button", { name: /^Duplicate/ }));
    await waitFor(() => expect(layerNames().length).toBe(sent.length + 1));
    const later = layerNames();
    await act(async () => go());
    await act(() => new Promise<void>((r) => setTimeout(r, 100)));
    expect(screen.getByTestId("stack-builder")).toBeTruthy();
    expect(layerNames()).toEqual(later);
    expect(screen.getByText("Unsaved")).toBeTruthy();
  });
});

const STAYED = "You made more changes since, so this page is still open.";
const hold = () => {
  const real = api.putStack;
  let go!: () => void;
  const gate = new Promise<void>((resolve) => (go = resolve));
  const write = vi.spyOn(api, "putStack").mockImplementationOnce(async (...args) => {
    await gate;
    return real(...args);
  });
  return { write, go: () => act(async () => go()) };
};
const duplicate = () => fireEvent.click(screen.getByRole("button", { name: /^Duplicate/ }));
const pause = () => act(() => new Promise<void>((r) => setTimeout(r, 200)));
const prompted = async (key: RegExp) => {
  const dialog = await screen.findByRole("alertdialog", { name: "Unsaved changes" });
  fireEvent.click(within(dialog).getByRole("button", { name: key }));
};

describe("a stack builder that stays open after Save and leave (#473)", () => {
  it("says why", async () => {
    await openBuilder();
    const { write, go } = hold();
    duplicate();
    fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
    await prompted(/^Save/);
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    duplicate();
    await go();
    // #798: one message says both, the save and why the page is still open.
    const why = await screen.findByText(STAYED);
    const note = why.closest(".notify-body")!;
    expect(note.textContent).toContain("is saved. No group plays it yet.");
    expect(document.querySelectorAll(".notify-body")).toHaveLength(1);
  });

  it.each(["stayed", "failed"])("forgets the code editor it was asked for when it %s", async (how) => {
    await openBuilder();
    const { write, go } = hold();
    if (how === "failed") {
      write.mockReset().mockRejectedValueOnce(new ApiFailure(500, "internal", "the disk is full"));
    }
    duplicate();
    fireEvent.click(screen.getByText("New HTML effect"));
    await prompted(/^Save/);
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    if (how === "stayed") {
      duplicate();
      await go();
    }
    await pause();
    fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
    await prompted(/^Discard/);
    await pause();
    expect(screen.queryByTestId("new-effect")).toBeNull();
  });

  it("reads saved after Undo to what was sent, whatever order the answer names its fields in", async () => {
    await openBuilder();
    const { write, go } = hold();
    const flip = (value: unknown): unknown =>
      Array.isArray(value)
        ? value.map(flip)
        : value !== null && typeof value === "object"
          ? Object.fromEntries(Object.entries(value).reverse().map(([k, v]) => [k, flip(v)]))
          : value;
    const real = write.getMockImplementation()!;
    write.mockReset().mockImplementationOnce(async (...args) => flip(await real(...args)) as Stack);
    duplicate();
    fireEvent.click(saveKey());
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    duplicate();
    await go();
    await pause();
    fireEvent.click(screen.getByRole("button", { name: /^Undo/ }));
    await pause();
    expect(screen.queryByText("Unsaved")).toBeNull();
  });
});

describe("the stack builder's Save and leave, with a reply of the daemon's own (#473)", () => {
  it("leaves when nothing was edited since, though the daemon stored another value", async () => {
    await openBuilder();
    const real = api.putStack;
    const write = vi.spyOn(api, "putStack").mockImplementationOnce(async (...args) => {
      const reply = structuredClone(await real(...args));
      reply.layers[0]!.opacity = 41;
      return reply;
    });
    duplicate();
    fireEvent.click(screen.getByRole("button", { name: "Back to the effects" }));
    await prompted(/^Save/);
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("stack-builder")).toBeNull());
    expect(screen.queryByText(STAYED)).toBeNull();
  });
});

describe("a refused layer (#798)", () => {
  const full = async () => {
    await openBuilder();
    for (let i = 0; i < 5; i++) duplicate();
  };
  it("is one line in the inspector, and no toast, while the inspector is on screen", async () => {
    await full();
    duplicate();
    expect((await screen.findAllByText(/A stack holds/)).length).toBeGreaterThan(0);
    expect(document.querySelector(".notify-body")).toBeNull();
  });
});

describe("a refused stack Save (#798)", () => {
  it("brings its card into view", async () => {
    await openBuilder();
    const seen = vi.spyOn(Element.prototype, "scrollIntoView");
    vi.spyOn(api, "putStack").mockRejectedValueOnce(new ApiFailure(500, "internal", "Couldn't save the stack."));
    fireEvent.click(saveKey());
    await screen.findByText("The stack could not be saved");
    await waitFor(() => expect(seen.mock.contexts.some((el) => (el as Element).id === "stack-save-error")).toBe(true));
  });
});
