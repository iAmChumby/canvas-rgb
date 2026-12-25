import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightView } from "@/proto/LightView";
import type { Pattern } from "@/proto/Pattern";

// #740: the pattern editor's shape and LED-order keys write the light at once. This file proves
// the guarded restore: a record per light, field by field, after the writes in flight, on every
// leave, kept by a failed save and cleared by one that lands, retried when it fails, finished by
// the next open after a window close, and one PATCH carrying every field.

const { api, apiConfig } = vi.hoisted(() => ({
  api: {
    putPatternDraft: vi.fn(),
    deleteDraft: vi.fn(),
    lights: { patch: vi.fn(), list: vi.fn() },
    identify: vi.fn(),
  },
  apiConfig: vi.fn(),
}));

vi.mock("@/lib/endpoints", async (importOriginal) => ({ ...(await importOriginal<typeof import("@/lib/endpoints")>()), api }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiConfig,
}));

import { patchSnap } from "@/lib/store";
import { PatternEditor } from "@/views/patterns/PatternEditor";
import { ORDER_KEY } from "@/views/patterns/useLightOrder";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OFF = "#000000";

/** The fake daemon's lights, patched as the real one would patch them. */
let views: LightView[] = [];

beforeAll(() => {
  if (!("PointerEvent" in window)) {
    class PE extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
  HTMLCanvasElement.prototype.getContext = (() => ({
    setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, stroke() {}, fill() {},
    fillStyle: "", strokeStyle: "", lineWidth: 1,
  })) as unknown as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.getBoundingClientRect = () =>
    ({ left: 0, top: 0, width: 400, height: 400, right: 400, bottom: 400, x: 0, y: 0, toJSON() {} }) as DOMRect;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
  window.matchMedia = (() => ({
    matches: false, media: "", addEventListener() {}, removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
  vi.stubGlobal("requestAnimationFrame", () => 1);
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
});

beforeEach(() => {
  window.localStorage.clear();
  views = [];
  api.putPatternDraft.mockReset().mockResolvedValue({
    active: true, props: {}, lease_remaining_ms: 15_000, heartbeat_ms: 5_000, lease_ms: 15_000,
  } as DraftStatus);
  api.deleteDraft.mockReset().mockResolvedValue({ active: false });
  api.identify.mockReset().mockResolvedValue({ ok: true });
  apiConfig.mockReset().mockResolvedValue({ base_url: "http://daemon", token: "tok" });
  // The fake daemon keeps the light: the same normalisation the real patch has (0 forward is no
  // first LED), so a test sees what the person would.
  api.lights.patch.mockReset().mockImplementation(async (id: string, patch: LightPatch) => {
    views = views.map((view) => (view.light.id === id ? applied(view, patch) : view));
    return views.find((view) => view.light.id === id);
  });
  api.lights.list.mockReset().mockImplementation(async () => ({ lights: views }));
  patchSnap({ lights: null, devices: null });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  patchSnap({ lights: null, devices: null });
});

function applied(view: LightView, patch: LightPatch): LightView {
  const reversed = patch.reversed ?? view.light.reversed;
  const first =
    patch.first_led === undefined
      ? view.light.first_led
      : patch.first_led === 0 && !reversed
        ? undefined
        : patch.first_led;
  return {
    ...view,
    light: {
      ...view.light,
      arrangement: patch.arrangement ?? view.light.arrangement,
      reversed,
      first_led: first,
    },
  };
}

function light(first_led?: number, reversed = false, id = "fake:a#z0"): LightView {
  return {
    light: {
      id, device_id: id.slice(0, id.indexOf("#")), zone_index: 0, arrangement: "ring", reversed, first_led,
    } as LightView["light"],
    led_count: 8,
    connected: true,
    label: id === "fake:a#z0" ? "Fan 1" : "Fan 2",
  };
}

function device(id = "fake:a"): DeviceInfo {
  return {
    id,
    name: id,
    zones: [{ index: 0, name: "zone0", kind: { type: "linear" }, led_count: 8, min_leds: 8, max_leds: 8, resizable: false }],
    connected: true,
  } as unknown as DeviceInfo;
}

function blank(leds = 8): Pattern {
  return {
    id: "pattern:Fan",
    built_on: { led_count: leds, arrangement: "ring" },
    frames: [{ colors: Array.from({ length: leds }, () => OFF), hold: 0 }],
    motion: { type: "none" },
  };
}

function show(onCancel = vi.fn(), onSave = vi.fn()) {
  patchSnap({ lights: [...views], devices: [device("fake:a"), device("fake:b")] });
  const view = render(<PatternEditor pattern={blank()} onSave={onSave} onCancel={onCancel} />);
  return { view, onCancel, onSave };
}

const settle = () => act(async () => {});
const notch = () => screen.getByTestId("first-led-notch");
const arrow = (key: string) => act(async () => { fireEvent.keyDown(notch(), { key }); });
const undo = () => screen.getByRole("button", { name: /^Undo/ });
const leaveWith = async (key: string) => {
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: key }));
  });
  await settle();
};

describe("the pattern editor's guarded LED-order restore (#740)", () => {
  it("an LED-order change alone is unsaved, and Discard puts it back (guard 4)", async () => {
    views = [light(2)];
    const { onCancel } = show();
    await settle();
    await arrow("ArrowRight");
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 3 });
    expect(screen.getByText("Unsaved changes")).toBeTruthy();

    await leaveWith("Discard");
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 2, reversed: false });
    expect(onCancel).toHaveBeenCalled();
  });

  it("the first LED and the direction are undo steps that write the light back (guard 4)", async () => {
    views = [light(2)];
    show();
    await settle();
    await arrow("ArrowRight");
    await act(async () => { fireEvent.click(undo()); });
    await settle();
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 2 });

    await act(async () => { fireEvent.click(screen.getByTestId("led-order-direction")); });
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { reversed: true, first_led: 2 });
    await act(async () => { fireEvent.click(undo()); });
    await settle();
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { reversed: false, first_led: 2 });
    // Back where it started: nothing unsaved is left, so Cancel asks nothing.
    expect(screen.queryByText("Unsaved changes")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("keeps a record per light, and puts each one back (guard 1)", async () => {
    views = [light(0), light(0, false, "fake:b#z0")];
    show();
    await settle();
    await arrow("ArrowRight");
    fireEvent.click(screen.getByRole("combobox", { name: "Which light the shape change writes to" }));
    fireEvent.click(screen.getByRole("option", { name: "Fan 2" }));
    await arrow("ArrowRight");

    await leaveWith("Discard");
    expect(api.lights.patch.mock.calls.slice(2)).toEqual([
      ["fake:a#z0", { first_led: 0, reversed: false }],
      ["fake:b#z0", { first_led: 0, reversed: false }],
    ]);
  });

  it("puts a field back only while it is still ours, and names one changed elsewhere (guard 2)", async () => {
    views = [light(0)];
    const { onCancel } = show();
    await settle();
    await act(async () => { fireEvent.click(screen.getByRole("radio", { name: "Line" })); });
    await act(async () => { fireEvent.click(screen.getByTestId("led-order-direction")); });
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { reversed: true, first_led: 0 });
    // Another window moves the notch meanwhile.
    views = [{ ...views[0]!, light: { ...views[0]!.light, first_led: 3 } }];
    await act(async () => { patchSnap({ lights: [...views] }); });

    await leaveWith("Discard");
    // The shape is ours and goes back; the LED order is someone else's and stays.
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { arrangement: "ring" });
    expect(views[0]!.light.first_led).toBe(3);
    expect(screen.getByText(/changed elsewhere/)).toBeTruthy();
    expect(onCancel).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(screen.getByTestId("led-order-leave-anyway"));
      // The guard's entry is dropped with a Back, which lands a turn later.
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(onCancel).toHaveBeenCalled();
  });

  it("waits for a write in flight before it puts anything back (guard 3)", async () => {
    views = [light(0)];
    const { onCancel } = show();
    await settle();
    await arrow("ArrowRight");
    let land: () => void = () => {};
    api.lights.patch.mockImplementationOnce(
      (id: string, patch: LightPatch) =>
        new Promise((resolve) => {
          land = () => {
            views = views.map((view) => (view.light.id === id ? applied(view, patch) : view));
            resolve(views[0]!);
          };
        }),
    );
    await arrow("ArrowRight");
    expect(api.lights.patch).toHaveBeenCalledTimes(2);

    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Discard" })); });
    await settle();
    // The late write has not landed, so the restore waits: it would be undone by it.
    expect(api.lights.patch).toHaveBeenCalledTimes(2);
    expect(onCancel).not.toHaveBeenCalled();

    await act(async () => { land(); await Promise.resolve(); });
    await settle();
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 0, reversed: false });
    expect(onCancel).toHaveBeenCalled();
  });

  it("Save keeps the new layout and clears the record (guard 5)", async () => {
    views = [light(0)];
    const { view } = show(vi.fn(), vi.fn().mockResolvedValue(undefined));
    await settle();
    await act(async () => { fireEvent.click(screen.getByRole("radio", { name: "Line" })); });
    expect(window.localStorage.getItem(ORDER_KEY)).not.toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(window.localStorage.getItem(ORDER_KEY)).toBeNull();

    view.unmount();
    await settle();
    // The saved layout is the light's: the leave has nothing to put back.
    expect(api.lights.patch).toHaveBeenCalledTimes(1);
  });

  it("a save that fails keeps the record, and the leave still puts the light back (guard 5)", async () => {
    views = [light(0)];
    const { view } = show(vi.fn(), vi.fn().mockRejectedValue(new Error("the daemon could not write it")));
    await settle();
    await arrow("ArrowRight");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(window.localStorage.getItem(ORDER_KEY)).not.toBeNull();

    view.unmount();
    await settle();
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 0, reversed: false });
  });

  it("a restore that fails keeps the editor open with the reason and a retry (guard 6)", async () => {
    views = [light(0)];
    const { onCancel } = show();
    await settle();
    await arrow("ArrowRight");
    api.lights.patch.mockRejectedValueOnce(new Error("the light file could not be saved"));

    await leaveWith("Discard");
    expect(onCancel).not.toHaveBeenCalled();
    expect(screen.getByText("the light file could not be saved")).toBeTruthy();

    await act(async () => { fireEvent.click(screen.getByTestId("led-order-retry")); });
    await settle();
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 0, reversed: false });
    expect(onCancel).toHaveBeenCalled();
  });

  it("a closing window leaves the record for the next open instead of patching blindly (#917 A-191)", async () => {
    views = [light(0)];
    show();
    await settle();
    await arrow("ArrowRight");
    // Another window changes the same light before this one closes.
    views = [light(5)];
    patchSnap({ lights: [...views], devices: [device("fake:a"), device("fake:b")] });
    const sent: { url: string; init: RequestInit }[] = [];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
      sent.push({ url, init });
      return new Response("{}");
    }));
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {};
    window.dispatchEvent(new Event("pagehide"));
    await settle();
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;

    // Nothing was sent on the way out: the other window's change is not overwritten. The record
    // this editor wrote stays in browser storage, for the next open to offer or name.
    expect(sent).toHaveLength(0);
    const stored = JSON.parse(window.localStorage.getItem(ORDER_KEY) ?? "{}") as Record<
      string,
      { original: { first_led: number }; last: { first_led: number } }
    >;
    expect(stored["fake:a#z0"]?.original.first_led).toBe(0);
    expect(stored["fake:a#z0"]?.last.first_led).toBe(1);
  });

  it("the next open offers to put back what a closed window left (guard 7)", async () => {
    window.localStorage.setItem(
      ORDER_KEY,
      JSON.stringify({
        "fake:a#z0": {
          original: { arrangement: "ring", first_led: 0, reversed: false },
          last: { arrangement: "ring", first_led: 3, reversed: false },
        },
      }),
    );
    views = [light(3)];
    show();
    await settle();
    expect(screen.getByText(/LED order from before the window closed/)).toBeTruthy();

    await act(async () => { fireEvent.click(screen.getByTestId("led-order-put-back")); });
    await settle();
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { first_led: 0, reversed: false });
    expect(window.localStorage.getItem(ORDER_KEY)).toBeNull();
  });

  it("a light changed again since is named and left alone (guard 7)", async () => {
    window.localStorage.setItem(
      ORDER_KEY,
      JSON.stringify({
        "fake:a#z0": {
          original: { arrangement: "ring", first_led: 0, reversed: false },
          last: { arrangement: "ring", first_led: 3, reversed: false },
        },
      }),
    );
    views = [light(5)];
    show();
    await settle();
    expect(screen.getByText(/changed elsewhere/)).toBeTruthy();
    expect(api.lights.patch).not.toHaveBeenCalled();
  });

  it("a mixed record is decided per field: our shape is offered, their LED order is named (#917 round 2)", async () => {
    window.localStorage.setItem(
      ORDER_KEY,
      JSON.stringify({
        "fake:a#z0": {
          original: { arrangement: "ring", first_led: 0, reversed: false },
          last: { arrangement: "strip", first_led: 3, reversed: false },
        },
      }),
    );
    // The shape still holds what the closed window wrote; another window moved the notch since.
    const ours = light(5);
    views = [{ ...ours, light: { ...ours.light, arrangement: "strip" as LightView["light"]["arrangement"] } }];
    show();
    await settle();
    expect(screen.getByText(/LED order from before the window closed/)).toBeTruthy();
    expect(screen.getByText(/changed elsewhere/)).toBeTruthy();

    await act(async () => { fireEvent.click(screen.getByTestId("led-order-put-back")); });
    await settle();
    // Only our field goes back; the LED order another window changed stays theirs.
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { arrangement: "ring" });
    expect(window.localStorage.getItem(ORDER_KEY)).toBeNull();
  });

  it("the record holds the intended value before the PATCH answers, so a close mid-write is not misread (#917 round 2)", async () => {
    views = [light(2)];
    let releasePatch: () => void = () => {};
    api.lights.patch.mockImplementation(
      (id: string, patch: LightPatch) =>
        new Promise<LightView>((resolve) => {
          releasePatch = () => {
            views = views.map((w) => (w.light.id === id ? applied(w, patch) : w));
            resolve(views.find((w) => w.light.id === id)!);
          };
        }),
    );
    show();
    await settle();
    await arrow("ArrowRight");
    // The PATCH is on its way and unanswered, but the record already says what it intends: a
    // window closed now reopens to its own change offered, not a stranger's named.
    const stored = JSON.parse(window.localStorage.getItem(ORDER_KEY) ?? "{}") as Record<
      string,
      { last: { first_led: number } }
    >;
    expect(stored["fake:a#z0"]?.last.first_led).toBe(3);
    await act(async () => { releasePatch(); });
    await settle();
  });

  it("one PATCH carries the shape, the first LED and the direction", async () => {
    views = [light(0)];
    show();
    await settle();
    await act(async () => { fireEvent.click(screen.getByRole("radio", { name: "Line" })); });
    await arrow("ArrowRight");
    await act(async () => { fireEvent.click(screen.getByTestId("led-order-direction")); });
    const before = api.lights.patch.mock.calls.length;

    await leaveWith("Discard");
    expect(api.lights.patch.mock.calls.slice(before)).toEqual([
      ["fake:a#z0", { arrangement: "ring", first_led: 0, reversed: false }],
    ]);
  });

  it("says the shape and the LED order apply at once (guard 8)", async () => {
    views = [light(0)];
    show();
    await settle();
    expect(screen.getByText("Shape and LED order change the light at once.")).toBeTruthy();
    expect(screen.getByRole("group", { name: "LED order, applied to the light at once" })).toBeTruthy();
  });

  it("a restore in flight owns the light: the keys are off and a press cannot land after it (guard 3)", async () => {
    views = [light(0)];
    const { onCancel } = show();
    await settle();
    await act(async () => { fireEvent.click(screen.getByTestId("led-order-direction")); });
    expect(api.lights.patch).toHaveBeenLastCalledWith("fake:a#z0", { reversed: true, first_led: 0 });

    // The restore's own PATCH is held open: everything below happens while it is in flight.
    let land: () => void = () => {};
    api.lights.patch.mockImplementationOnce((id: string, patch: LightPatch) =>
      new Promise((resolve) => {
        land = () => {
          views = views.map((view) => (view.light.id === id ? applied(view, patch) : view));
          resolve(views[0]!);
        };
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Discard" })); });
    await settle();

    // The LED-order keys are off while the light is being put back, and the record is kept.
    expect((screen.getByTestId("led-order-direction") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("first-led-notch").getAttribute("tabindex")).toBe("-1");
    expect(screen.getByTestId("first-led-notch").getAttribute("aria-disabled")).toBe("true");
    expect((screen.getByRole("radio", { name: "Line" }) as HTMLButtonElement).disabled).toBe(true);
    expect(window.localStorage.getItem(ORDER_KEY)).not.toBeNull();
    const before = api.lights.patch.mock.calls.length;
    fireEvent.click(screen.getByTestId("led-order-direction"));
    expect(api.lights.patch.mock.calls.length).toBe(before);

    // Released: the light ends at its original values and the record is gone.
    await act(async () => {
      land();
      await Promise.resolve();
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await settle();
    expect(views[0]!.light.first_led ?? 0).toBe(0);
    expect(views[0]!.light.reversed).toBe(false);
    expect(window.localStorage.getItem(ORDER_KEY)).toBeNull();
    expect(onCancel).toHaveBeenCalled();
  });

  it("Save waits for the shape's held write, and saves the shape the light has (input A, guard 5)", async () => {
    views = [light(0)];
    const onSave = vi.fn().mockResolvedValue(undefined);
    show(vi.fn(), onSave);
    await settle();

    let land: () => void = () => {};
    api.lights.patch.mockImplementationOnce((id: string, patch: LightPatch) =>
      new Promise((resolve) => {
        land = () => {
          views = views.map((view) => (view.light.id === id ? applied(view, patch) : view));
          resolve(views[0]!);
        };
      }),
    );
    await act(async () => { fireEvent.click(screen.getByRole("radio", { name: "Line" })); });
    // The light write has not landed; Save is pressed.
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(onSave).not.toHaveBeenCalled();

    await act(async () => { land(); await Promise.resolve(); });
    await settle();
    expect(onSave).toHaveBeenCalledTimes(1);
    // The saved document carries the shape the light has, and the record is settled with it.
    expect((onSave.mock.calls[0]![0] as Pattern).built_on.arrangement).toBe("strip");
    expect(views[0]!.light.arrangement).toBe("strip");
    expect(window.localStorage.getItem(ORDER_KEY)).toBeNull();
  });

  it("Save locks the LED-order keys, so nothing is written while it is in flight (input B, guard 5)", async () => {
    views = [light(0)];
    let saveLanded: () => void = () => {};
    const onSave = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          saveLanded = resolve;
        }),
    );
    show(vi.fn(), onSave);
    await settle();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(onSave).toHaveBeenCalledTimes(1);
    // The keys wait for the save: a press now would land after the document was captured.
    expect((screen.getByTestId("led-order-direction") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("radio", { name: "Line" }) as HTMLButtonElement).disabled).toBe(true);
    const before = api.lights.patch.mock.calls.length;
    fireEvent.click(screen.getByTestId("led-order-direction"));
    expect(api.lights.patch.mock.calls.length).toBe(before);

    await act(async () => { saveLanded(); await Promise.resolve(); });
    await settle();
    expect((screen.getByTestId("led-order-direction") as HTMLButtonElement).disabled).toBe(false);
    expect(views[0]!.light.reversed).toBe(false);
  });

  it("Save holds Undo and Redo too, so a shape step cannot be written back after the capture (guard 5)", async () => {
    views = [light(0)];
    let saveLanded: () => void = () => {};
    const onSave = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          saveLanded = resolve;
        }),
    );
    show(vi.fn(), onSave);
    await settle();
    // A shape step lands on the light and on the undo stack.
    fireEvent.click(screen.getByRole("radio", { name: "Line" }));
    await settle();
    const undo = screen.getByRole("button", { name: /^Undo/ }) as HTMLButtonElement;
    expect(undo.disabled).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(onSave).toHaveBeenCalledTimes(1);
    const locked = screen.getByRole("button", { name: /^Undo/ }) as HTMLButtonElement;
    expect(locked.disabled).toBe(true);
    const before = api.lights.patch.mock.calls.length;
    fireEvent.click(locked);
    expect(api.lights.patch.mock.calls.length).toBe(before);

    await act(async () => { saveLanded(); await Promise.resolve(); });
    await settle();
    expect((screen.getByRole("button", { name: /^Undo/ }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("Save keeps a record the saved document does not describe, and the editor stays unsaved (guard 5)", async () => {
    views = [light(0)];
    const onSave = vi.fn().mockResolvedValue(undefined);
    show(vi.fn(), onSave);
    await settle();
    await arrow("ArrowRight");
    expect(window.localStorage.getItem(ORDER_KEY)).not.toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(onSave).toHaveBeenCalledTimes(1);
    // The document carries no first LED or direction: the record stays, and so does the mark.
    expect(window.localStorage.getItem(ORDER_KEY)).not.toBeNull();
    expect(screen.getByText("Unsaved changes")).toBeTruthy();
  });

  it("the unsaved mark is on as soon as a light write is pressed, not when it lands (guard 4)", async () => {
    views = [light(0)];
    show();
    await settle();
    let land: () => void = () => {};
    api.lights.patch.mockImplementationOnce((id: string, patch: LightPatch) =>
      new Promise((resolve) => {
        land = () => {
          views = views.map((view) => (view.light.id === id ? applied(view, patch) : view));
          resolve(views[0]!);
        };
      }),
    );
    await act(async () => { fireEvent.keyDown(notch(), { key: "ArrowRight" }); });
    // The write has not landed, and the change already counts as unsaved.
    expect(screen.getByText("Unsaved changes")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    await act(async () => { land(); await Promise.resolve(); });
    await settle();
  });
});
