import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { dismissNotifications, NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The Effects page's audit fixes, batch B: the starting-values autosave marker (#740), the
// delete's Undo and the panel following it (#737), the paused state of the tile badges (#741),
// the tile names that start with the visible name (#729), the controls on a file that did not
// load (#735), and the delete key away from the edit key (#757).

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
});

afterEach(() => {
  dismissNotifications();
  cleanup();
  vi.restoreAllMocks();
});

const mount = async () => {
  window.history.replaceState({}, "", "/effects/?state=stock");
  await act(async () => {
    await refreshAll();
  });
  return render(
    <>
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
        <NotifyHost />
      </StripSlotsProvider>
    </>,
  );
};

const openEffect = async (name: RegExp | string) => {
  fireEvent.click(await screen.findByRole("button", { name }));
  // The panel still shows the previous effect while this one's detail loads (#918 A-122), and
  // its controls are held until the heading is this effect's: wait for the picked effect itself.
  await screen.findByRole("heading", { name });
};

describe("the starting values' autosave", () => {
  it("says Saving, then Saved, so a kept change is not the number alone", async () => {
    const view = await mount();
    await openEffect(/^Aurora/);
    const slider = await waitFor(() => {
      const found = view.container.querySelector('[role="slider"]') as HTMLElement | null;
      if (!found) throw new Error("no slider yet");
      return found;
    });
    fireEvent.keyDown(slider, { key: "ArrowRight" });
    expect(screen.getByText("Saving")).toBeTruthy();
    expect(await screen.findByText("Saved")).toBeTruthy();
  });

  it("says Not saved with a Try again when the write fails, and the retry saves", async () => {
    const view = await mount();
    await openEffect(/^Aurora/);
    const slider = await waitFor(() => {
      const found = view.container.querySelector('[role="slider"]') as HTMLElement | null;
      if (!found) throw new Error("no slider yet");
      return found;
    });
    const patch = vi.spyOn(api, "patchEffectDefaults").mockRejectedValueOnce(new Error("the daemon did not answer"));
    fireEvent.keyDown(slider, { key: "ArrowRight" });
    expect(await screen.findByText("Not saved")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Saved")).toBeTruthy();
    expect(patch).toHaveBeenCalledTimes(2);
  });
});

describe("deleting an effect", () => {
  it("offers Undo, closes the panel, and puts the effect back", async () => {
    await mount();
    await openEffect(/^Ink Drop/);
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Ink Drop" }));

    // The message names what went, and the panel no longer shows it.
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Ink Drop" })).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: /^Ink Drop/ })).toBeTruthy();
  });

  it("shows the refusal when a scene plays it, and Delete anyway forces it", async () => {
    await mount();
    await openEffect(/^Ink Drop/);
    const remove = vi.spyOn(api, "deleteEffect");
    remove.mockRejectedValueOnce(
      new ApiFailure(
        409,
        "conflict",
        "ink-drop plays in Everything. Delete it anyway and the groups that play it go dark.",
      ),
    );
    remove.mockResolvedValueOnce({ ok: true, id: "html:ink-drop" });
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Ink Drop" }));

    // The daemon's own sentence, naming the scene, beside the forced key.
    expect(await screen.findByText(/plays in Everything/)).toBeTruthy();
    expect(remove.mock.calls[0]).toEqual(["html:ink-drop", false, false]);
    fireEvent.click(screen.getByRole("button", { name: "Delete anyway" }));
    await waitFor(() => expect(remove).toHaveBeenCalledTimes(2));
    expect(remove.mock.calls[1]).toEqual(["html:ink-drop", false, true]);
  });
});

describe("undoing an effect delete (#916 A-017)", () => {
  /** The detail Ink Drop opens with, enriched: a tuned starting value, a star, one preset. */
  const enrich = () => {
    const original = api.effect.bind(api);
    vi.spyOn(api, "effect").mockImplementation(async (id: string) => {
      const d = await original(id);
      return {
        ...d,
        favorite: true,
        props: { ...d.props, speed: { type: "number", value: 42 } },
        user_presets: [{ name: "Mine", props: { speed: { type: "number", value: 9 } } }],
      } as Awaited<ReturnType<typeof api.effect>>;
    });
  };

  it("puts back the starting values, the star and the presets too", async () => {
    await mount();
    enrich();
    const patch = vi.spyOn(api, "patchEffectDefaults").mockResolvedValue(undefined);
    const star = vi.spyOn(api, "setFavorite").mockResolvedValue(undefined);
    const preset = vi
      .spyOn(api, "createPreset")
      .mockResolvedValue({ user_presets: [{ name: "Mine", props: { speed: { type: "number", value: 9 } } }] } as never);
    await openEffect(/^Ink Drop/);
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete with presets" }));
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(patch).toHaveBeenCalledTimes(1));
    const newId = patch.mock.calls[0]?.[0] as string;
    expect(patch.mock.calls[0]?.[1]).toEqual(expect.objectContaining({ speed: { type: "number", value: 42 } }));
    expect(star).toHaveBeenCalledWith(newId, { favorite: true });
    expect(preset).toHaveBeenCalledWith(newId, { name: "Mine", props: { speed: { type: "number", value: 9 } } });
  });

  it("says what could not be put back when part of the replay fails", async () => {
    await mount();
    enrich();
    vi.spyOn(api, "patchEffectDefaults").mockResolvedValue(undefined);
    vi.spyOn(api, "setFavorite").mockRejectedValue(new Error("the star did not save"));
    vi.spyOn(api, "createPreset").mockResolvedValue({ user_presets: [] } as never);
    await openEffect(/^Ink Drop/);
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete with presets" }));
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText(/could not be put back/)).toBeTruthy();
  });

  it("captures the starting values and the star as they are at the delete, not as they loaded (#916 review)", async () => {
    // The daemon's truth, changed by the page's own writes after the detail loaded.
    const daemon = { speed: 14, favorite: false };
    const original = api.effect.bind(api);
    vi.spyOn(api, "effect").mockImplementation(async (id: string) => {
      const d = await original(id);
      return {
        ...d,
        favorite: daemon.favorite,
        props: { ...d.props, speed: { type: "number", value: daemon.speed } },
        user_presets: [],
      } as Awaited<ReturnType<typeof api.effect>>;
    });
    const patch = vi.spyOn(api, "patchEffectDefaults").mockImplementation(async (_id: string, props: Record<string, { type: string; value: unknown }>) => {
      const speed = props.speed;
      if (speed?.type === "number" && typeof speed.value === "number") daemon.speed = speed.value;
      return undefined as never;
    });
    const star = vi.spyOn(api, "setFavorite").mockImplementation(async (_id: string, body: { favorite: boolean }) => {
      daemon.favorite = body.favorite;
      return undefined as never;
    });
    await mount();
    await openEffect(/^Ink Drop/);

    // Edit the speed after the detail loaded (the autosave saves it) and star the effect.
    const slider = await waitFor(() => {
      const found = Array.from(document.querySelectorAll<HTMLElement>('[role="slider"]')).find(
        (el) => el.getAttribute("aria-valuenow") === "14",
      );
      if (!found) throw new Error("no speed slider yet");
      return found;
    });
    fireEvent.keyDown(slider, { key: "ArrowRight" });
    await waitFor(() => expect(daemon.speed).toBe(15));
    // The tile's star and the detail panel's chip share the name; either toggles the same star.
    const starButtons = await screen.findAllByRole("button", { name: "Favorite Ink Drop" });
    fireEvent.click(starButtons[0] as HTMLElement);
    await waitFor(() => expect(daemon.favorite).toBe(true));
    const patchesBeforeDelete = patch.mock.calls.length;
    const starsBeforeDelete = star.mock.calls.length;

    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Ink Drop" }));
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(patch.mock.calls.length).toBeGreaterThan(patchesBeforeDelete));
    const replay = patch.mock.calls.slice(patchesBeforeDelete);
    // The replay carries the speed edited after the load (15), not the loaded one (14)...
    expect(replay.some(([, props]) => (props as { speed?: { value: unknown } }).speed?.value === 15)).toBe(true);
    const newId = replay[0]?.[0] as string;
    // ...and the star toggled after the load comes back on the new id.
    expect(star.mock.calls.slice(starsBeforeDelete)).toContainEqual([newId, { favorite: true }]);
  });

  it("waits for a starting-values write already on its way before capturing at the delete (#916 round 2)", async () => {
    // The daemon's truth. The first defaults write is held open: the debounce has fired and the
    // batch has left `pending`, so a plain `await flush()` returns before it lands.
    const daemon = { speed: 14, favorite: false };
    const original = api.effect.bind(api);
    vi.spyOn(api, "effect").mockImplementation(async (id: string) => {
      const d = await original(id);
      return {
        ...d,
        favorite: daemon.favorite,
        props: { ...d.props, speed: { type: "number", value: daemon.speed } },
        user_presets: [],
      } as Awaited<ReturnType<typeof api.effect>>;
    });
    let landPatch: (() => void) | null = null;
    let holdPatch = true;
    const patch = vi.spyOn(api, "patchEffectDefaults").mockImplementation(
      async (_id: string, props: Record<string, { type: string; value: unknown }>) => {
        const speed = props.speed;
        if (holdPatch) {
          holdPatch = false;
          await new Promise<void>((resolve) => {
            landPatch = resolve;
          });
        }
        if (speed?.type === "number" && typeof speed.value === "number") daemon.speed = speed.value;
        return undefined as never;
      },
    );
    const star = vi.spyOn(api, "setFavorite").mockResolvedValue(undefined);
    await mount();
    await openEffect(/^Ink Drop/);

    const slider = await waitFor(() => {
      const found = Array.from(document.querySelectorAll<HTMLElement>('[role="slider"]')).find(
        (el) => el.getAttribute("aria-valuenow") === "14",
      );
      if (!found) throw new Error("no speed slider yet");
      return found;
    });
    fireEvent.keyDown(slider, { key: "ArrowRight" }); // 14 -> 15
    await waitFor(() => expect(patch).toHaveBeenCalledTimes(1));
    expect(daemon.speed).toBe(14); // The write is on its way, not landed.

    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Ink Drop" }));
    // The delete cannot capture yet: the write it must capture after has not landed.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80));
    });
    expect(screen.queryByText("Deleted Ink Drop")).toBeNull();

    await act(async () => {
      landPatch?.();
    });
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();
    expect(daemon.speed).toBe(15);
    const patchesBeforeUndo = patch.mock.calls.length;

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(patch.mock.calls.length).toBeGreaterThan(patchesBeforeUndo));
    const replay = patch.mock.calls.slice(patchesBeforeUndo);
    expect(replay.some(([, props]) => (props as { speed?: { value: unknown } }).speed?.value === 15)).toBe(true);
    expect(star).not.toHaveBeenCalled();
  });

  it("waits for a star write already on its way before capturing at the delete (#916 round 2)", async () => {
    const daemon = { speed: 14, favorite: false };
    const original = api.effect.bind(api);
    vi.spyOn(api, "effect").mockImplementation(async (id: string) => {
      const d = await original(id);
      return {
        ...d,
        favorite: daemon.favorite,
        props: { ...d.props, speed: { type: "number", value: daemon.speed } },
        user_presets: [],
      } as Awaited<ReturnType<typeof api.effect>>;
    });
    vi.spyOn(api, "patchEffectDefaults").mockResolvedValue(undefined);
    let landStar: (() => void) | null = null;
    let holdStar = true;
    const star = vi.spyOn(api, "setFavorite").mockImplementation(async (_id: string, body: { favorite: boolean }) => {
      if (holdStar) {
        holdStar = false;
        await new Promise<void>((resolve) => {
          landStar = resolve;
        });
      }
      daemon.favorite = body.favorite;
      return undefined as never;
    });
    await mount();
    await openEffect(/^Ink Drop/);

    const starButtons = await screen.findAllByRole("button", { name: "Favorite Ink Drop" });
    fireEvent.click(starButtons[0] as HTMLElement);
    await waitFor(() => expect(star).toHaveBeenCalledTimes(1));
    expect(daemon.favorite).toBe(false); // The star write is on its way, not landed.

    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Ink Drop" }));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80));
    });
    expect(screen.queryByText("Deleted Ink Drop")).toBeNull();

    await act(async () => {
      landStar?.();
    });
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();
    expect(daemon.favorite).toBe(true);
    const starsBeforeUndo = star.mock.calls.length;

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(star.mock.calls.length).toBeGreaterThan(starsBeforeUndo));
    const replay = star.mock.calls.slice(starsBeforeUndo);
    const newId = replay[0]?.[0] as string;
    expect(replay).toContainEqual([newId, { favorite: true }]);
  });

  it("says what could not be put back when the detail cannot be read at the delete (#916 review)", async () => {
    await mount();
    let broken = false;
    const original = api.effect.bind(api);
    vi.spyOn(api, "effect").mockImplementation(async (id: string) => {
      if (broken) throw new Error("the detail did not answer");
      return original(id);
    });
    vi.spyOn(api, "patchEffectDefaults").mockResolvedValue(undefined);
    vi.spyOn(api, "setFavorite").mockResolvedValue(undefined);
    await openEffect(/^Ink Drop/);

    broken = true;
    fireEvent.click(await screen.findByRole("button", { name: "Delete effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Ink Drop" }));
    expect(await screen.findByText("Deleted Ink Drop")).toBeTruthy();
    broken = false;

    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    const warning = await screen.findByText(/could not be put back/);
    expect(warning.textContent).toContain("starting values");
  });
});

describe("the delete key", () => {
  it("stands apart from Edit code in the danger look", async () => {
    await mount();
    await openEffect(/^Ink Drop/);
    const edit = await screen.findByRole("button", { name: "Edit code" });
    const remove = screen.getByRole("button", { name: "Delete effect" });
    expect(edit.parentElement).not.toBe(remove.parentElement);
    expect(remove.className).toContain("btn-danger");
  });
});

describe("a file that did not load", () => {
  it("offers Replace file and Delete file beside the reason", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "1 file did not load" }));
    expect(await screen.findByText("Replace file")).toBeTruthy();

    const remove = vi.spyOn(api, "deleteEffect");
    fireEvent.click(screen.getByRole("button", { name: "Delete file" }));
    // A failed file has no Undo, so the delete asks first and Keep it removes nothing.
    expect(screen.getByText("Delete neon-grid.html from the effects folder? This cannot be undone.")).toBeTruthy();
    // The question takes focus on its safe answer, and Keep it hands focus back to Delete file.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Keep it" })));
    fireEvent.click(screen.getByRole("button", { name: "Keep it" }));
    expect(remove).not.toHaveBeenCalled();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Delete file" })));
    fireEvent.click(screen.getByRole("button", { name: "Delete file" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete neon-grid.html" }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("html:neon-grid"));
  });
});

describe("a tile's name", () => {
  it("starts with the name printed on it, not with a verb", async () => {
    await mount();
    expect(await screen.findByRole("button", { name: /^Aurora/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Open / })).toBeNull();
  });
});

describe("the lights paused", () => {
  it("draws the badges and the detail dot as paused, not running", async () => {
    await mount();
    const running = (await screen.findAllByText("running"))[0];
    if (!running) throw new Error("no running badge");
    fireEvent.click(running.closest("button") as HTMLButtonElement);
    expect(await screen.findByText("Running")).toBeTruthy();

    await act(async () => {
      await api.patchOutput({ power: "paused", brightness: null, warmth: null });
      await refreshAll();
    });
    expect(screen.queryAllByText("running")).toHaveLength(0);
    expect(screen.getAllByText("paused").length).toBeGreaterThan(0);
    expect(await screen.findByText("Paused")).toBeTruthy();

    // The next test's page is a running one again.
    await act(async () => {
      await api.patchOutput({ power: "running", brightness: null, warmth: null });
      await refreshAll();
    });
  });
});

describe("a failed file that could not be deleted (#798)", () => {
  it("says so under the file's row, with no toast", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "1 file did not load" }));
    vi.spyOn(api, "deleteEffect").mockRejectedValueOnce(new Error("the file is open elsewhere"));
    fireEvent.click(await screen.findByRole("button", { name: "Delete file" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete neon-grid.html" }));
    const line = await screen.findByText("neon-grid.html was not deleted: the file is open elsewhere");
    expect(line.closest("[role='alert']")?.textContent).toContain("Press Delete file again.");
    expect(screen.getByRole("button", { name: "Delete file" })).toBeTruthy();
    expect(document.querySelector(".notify-body")).toBeNull();
  });
});

describe("a failed delete's line (#798)", () => {
  it("stands below the keys, and is gone when the list is opened again", async () => {
    await mount();
    const chip = () => screen.getByRole("button", { name: "1 file did not load" });
    fireEvent.click(chip());
    vi.spyOn(api, "deleteEffect").mockRejectedValueOnce(new Error("the file is open elsewhere"));
    fireEvent.click(await screen.findByRole("button", { name: "Delete file" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete neon-grid.html" }));
    const line = await screen.findByText(/neon-grid.html was not deleted/);
    const key = screen.getByRole("button", { name: "Delete file" });
    expect(key.compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(chip());
    fireEvent.click(chip());
    await screen.findByRole("button", { name: "Delete file" });
    expect(screen.queryByText(/was not deleted/)).toBeNull();
  });
});
