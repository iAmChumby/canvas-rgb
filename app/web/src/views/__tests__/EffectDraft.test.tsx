import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { getSnap, patchSnap, refreshAll } from "@/lib/store";
import { editorContent } from "@/test/editor";
import { EffectsView } from "@/views/EffectsView";

// Try on the lights (D2.5) against the demo backend. `fast-draft` keeps the daemon's shape but
// runs the heartbeat every 300 ms and the lease at 900 ms, so the beats and the expiry can be
// watched (and tested) in a moment instead of fifteen seconds.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=html,fast-draft,presets");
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
beforeEach(() => {
  // The kept draft and the code-pane choice belong to one open, not to the next test.
  window.localStorage.clear();
  window.sessionStorage.clear();
});

type DraftCall = { method: string; at: number; props?: Record<string, { type: string; value: unknown }> };

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);
const draftCalls = () => ((globalThis as { __draft?: DraftCall[] }).__draft ??= []);

async function openEditor(name = "Sample HTML") {
  await refreshAll();
  const view = render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name }));
  await screen.findByRole("heading", { name });
  fireEvent.click(screen.getByRole("button", { name: "Edit code" }));
  await screen.findByTestId("effect-code");
  // The property controls (and the preset keys) appear with the first preview.
  await screen.findByText("Preview");
  return view;
}

/** Starts a draft and returns the gaps between the beats, in ms, after the first PUT. */
async function beatGaps(): Promise<number[]> {
  await openEditor();
  draftCalls().length = 0;
  fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
  await screen.findByText("Trying it on the lights.");
  await waitFor(() => expect(draftCalls().filter((c) => c.method === "PUT").length).toBeGreaterThanOrEqual(3), {
    timeout: 4000,
  });
  const times = draftCalls().filter((c) => c.method === "PUT").map((c) => c.at);
  return times.slice(1).map((at, i) => at - (times[i] ?? at));
}

/** Makes one group of the active scene play the sample effect in the snapshot, so Save tries to reload it. */
function markSamplePlaying() {
  const current = getSnap().scenes;
  if (!current) return;
  const scene = current.scenes.find((s) => s.id === current.active) ?? current.scenes[0];
  if (!scene) return;
  const first = scene.groups[0];
  if (!first) return;
  const changed = {
    ...scene,
    groups: [
      { ...first, plays: { type: "effect" as const, effect: "html:fixture-sample", props: {} } },
      ...scene.groups.slice(1),
    ],
  };
  patchSnap({ scenes: { ...current, scenes: current.scenes.map((s) => (s.id === changed.id ? changed : s)) } });
}

async function replaceSource(text: string) {
  const content = await editorContent();
  content.focus();
  fireEvent.keyDown(content, { key: "a", code: "KeyA", keyCode: 65, ctrlKey: true });
  await act(async () => {
    fireEvent.paste(content, { clipboardData: { getData: () => text } });
  });
}

const EDITED = `<!doctype html>
<head>
  <title>Edited sample</title>
  <meta description="The sample, edited in the app." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="40" />
</head>
<body style="margin: 0; padding: 0">
  <canvas id="stage" width="320" height="200"></canvas>
</body>
<script>
  var speed = 40;
  var ctx = document.getElementById("stage").getContext("2d");
  var t = 0;
  function draw() {
    ctx.fillStyle = "#0a0c12";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#7fd4ff";
    ctx.fillRect(20 + (t % 200), 80, 60, 40);
    t += 1;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>
`;

describe("the draft on the lights", () => {
  it("beats while it runs and Stop ends it", async () => {
    await openEditor();
    draftCalls().length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    // The first PUT started it; the beats follow every 300 ms.
    await waitFor(() => expect(draftCalls().filter((c) => c.method === "PUT").length).toBeGreaterThanOrEqual(3), {
      timeout: 3000,
    });
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    // The banner says it is restoring while the DELETE lands, then leaves the pane.
    await waitFor(() => expect(document.querySelector(".eff-draft")).toBeNull(), { timeout: 3000 });
    expect(draftCalls().some((c) => c.method === "DELETE")).toBe(true);
  });

  it("stops the draft when the editor unmounts, without a Done", async () => {
    const view = await openEditor();
    draftCalls().length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    // The page goes away (a route change, a close): only the editor's own cleanup can stop it.
    view.unmount();
    await waitFor(() => expect(draftCalls().some((c) => c.method === "DELETE")).toBe(true), { timeout: 3000 });
    expect(draftCalls().filter((c) => c.method === "DELETE").length).toBe(1);
  });

  it("stops the draft at once when the window closes, and says so if the window is shown again", async () => {
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    const stop = vi.spyOn(api, "deleteDraft");
    // The shell runs no unmount: it fires `pagehide`, hides the window and destroys it later.
    act(() => void window.dispatchEvent(new Event("pagehide")));
    expect(stop).toHaveBeenCalledTimes(1);
    expect(stop.mock.calls[0]?.[1]).toEqual({ keepalive: true });
    expect(document.querySelector(".eff-draft")).toBeNull();
    stop.mockRestore();
  });

  it("beats at the daemon's own interval: two heartbeat values give two rhythms", async () => {
    setState("html,fast-draft,presets");
    const fast = await beatGaps();
    cleanup();
    setState("html,slow-draft,presets");
    const slow = await beatGaps();
    cleanup();
    setState("html,fast-draft,presets");
    expect(fast.length).toBeGreaterThanOrEqual(2);
    expect(slow.length).toBeGreaterThanOrEqual(2);
    for (const gap of fast) {
      expect(gap).toBeGreaterThanOrEqual(200);
      expect(gap).toBeLessThanOrEqual(520);
    }
    for (const gap of slow) {
      expect(gap).toBeGreaterThanOrEqual(460);
      expect(gap).toBeLessThanOrEqual(980);
    }
    const mean = (g: number[]) => g.reduce((a, b) => a + b, 0) / g.length;
    expect(mean(slow) - mean(fast)).toBeGreaterThan(150);
  });

  it("sends a preset's values to the draft, never to activate", async () => {
    await openEditor();
    const before = getSnap().status?.active_effects?.[0];
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    draftCalls().length = 0;
    const patches = ((globalThis as { __patches?: unknown[] }).__patches ??= []);
    patches.length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Try Calm on the draft" }));
    await waitFor(() => expect(draftCalls().some((c) => c.method === "PUT")).toBe(true), { timeout: 3000 });
    const put = [...draftCalls()].reverse().find((c) => c.method === "PUT");
    expect(put?.props?.speed).toEqual({ type: "number", value: 12 });
    // While a draft runs the app never patches the active effect: the daemon would 404 on a
    // `draft:` id, and the saved effect must not change under the draft.
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(patches.length).toBe(0);
    // Nothing was activated: the effect on the lights is the draft, not the saved one.
    await act(async () => {
      await refreshAll();
    });
    expect(getSnap().status?.active_effects?.[0]).toBe(before);
  });

  it("ignores a preset answer that arrives after Stop (A-124)", async () => {
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");

    // The preset's PUT is held back: the person stops the draft before it answers.
    let release!: (v: Awaited<ReturnType<typeof api.putDraft>>) => void;
    const held = new Promise<Awaited<ReturnType<typeof api.putDraft>>>((resolve) => {
      release = resolve;
    });
    const original = api.putDraft;
    let presetPut = false;
    const spy = vi.spyOn(api, "putDraft").mockImplementation((...args: Parameters<typeof original>) => {
      if (!presetPut) {
        presetPut = true;
        return held;
      }
      return original.apply(api, args);
    });
    fireEvent.click(screen.getByRole("button", { name: "Try Calm on the draft" }));
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(document.querySelector(".eff-draft")).toBeNull(), { timeout: 3000 });

    // The held preset PUT answers now, after Stop ended the draft.
    await act(async () => {
      release({
        active: true,
        props: {},
        lease_remaining_ms: 15_000,
        heartbeat_ms: 300,
        lease_ms: 15_000,
      } as Awaited<ReturnType<typeof api.putDraft>>);
      await Promise.resolve();
    });
    await new Promise((resolve) => setTimeout(resolve, 350));
    // The banner stays off: nothing is beating for a draft nobody is trying any more.
    expect(document.querySelector(".eff-draft")).toBeNull();
    spy.mockRestore();
  });

  it("after a preset recovers a restoring draft, the next lease expiry polls again (A-116)", async () => {
    await openEditor();

    // The daemon answers PUTs only while `down` is false; its draft read always says the
    // draft is still on the lights, so the restore poll keeps asking until it is cancelled.
    let down = false;
    let draftReads = 0;
    const status = () =>
      ({
        active: true,
        props: {},
        lease_remaining_ms: 900,
        heartbeat_ms: 300,
        lease_ms: 900,
      }) as Awaited<ReturnType<typeof api.putDraft>>;
    const putSpy = vi.spyOn(api, "putDraft").mockImplementation(() => {
      if (down) return Promise.reject(new Error("canvas-rgb did not answer."));
      return Promise.resolve(status());
    });
    const readSpy = vi.spyOn(api, "draft").mockImplementation(() => {
      draftReads += 1;
      return Promise.resolve(status());
    });
    try {
      fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
      await screen.findByText("Trying it on the lights.");

      // A beat fails and the lease runs out: the editor polls for the draft's ending.
      down = true;
      expect(
        await screen.findByText(/Trying it on the lights, expiring in \d+s\./, {}, { timeout: 4000 }),
      ).toBeTruthy();
      expect(await screen.findByText("Restoring the previous effect", {}, { timeout: 4000 })).toBeTruthy();
      expect(draftReads).toBeGreaterThanOrEqual(1);
      const readsWhileRestoring = draftReads;

      // The beats go on failing meanwhile, and none of them takes the banner back to a count
      // that has run out.
      const beats = putSpy.mock.calls.length;
      await waitFor(() => expect(putSpy.mock.calls.length).toBeGreaterThan(beats + 1), { timeout: 4000 });
      expect(screen.getByText("Restoring the previous effect")).toBeTruthy();

      // While restoring, a preset PUT lands: the draft runs again and the poll is cancelled.
      down = false;
      fireEvent.click(screen.getByRole("button", { name: "Try Calm on the draft" }));
      await screen.findByText("Trying it on the lights.", {}, { timeout: 4000 });
      const readsAtRecovery = draftReads;
      expect(readsAtRecovery).toBeGreaterThanOrEqual(readsWhileRestoring);

      // The service drops again before any beat lands: this expiry must poll again, not sit
      // at "expiring in 0s" forever because the cancelled poll left the flag set.
      down = true;
      expect(await screen.findByText("Restoring the previous effect", {}, { timeout: 6000 })).toBeTruthy();
      expect(draftReads).toBeGreaterThan(readsAtRecovery);
    } finally {
      putSpy.mockRestore();
      readSpy.mockRestore();
    }
    // No Stop here: the draft on the demo backend was never really put, so the editor's own
    // unmount cleanup is the ending this test leaves it to.
  });

  it("shows the banner a reload opens with", async () => {
    // This tab starts the draft; a reload then reopens the editor over the same draft (#917
    // round 2: only this tab's own draft is adopted). A reload runs no unmount cleanup, so
    // the cleanup's DELETE is stubbed out for the unmount that stands in for it.
    const view = await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    const realDelete = api.deleteDraft;
    api.deleteDraft = async () => ({ active: true, props: {}, lease_remaining_ms: 15_000, heartbeat_ms: 5_000, lease_ms: 15_000 });
    view.unmount();
    api.deleteDraft = realDelete;
    cleanup();
    await openEditor();
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    draftCalls().length = 0;
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(draftCalls().some((c) => c.method === "DELETE")).toBe(true), { timeout: 3000 });
  });

  it("starts the draft once, even when the button is clicked twice", async () => {
    await openEditor();
    draftCalls().length = 0;
    const tryButton = screen.getByRole("button", { name: "Try on the lights" });
    fireEvent.click(tryButton);
    fireEvent.click(tryButton);
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    expect(draftCalls().filter((c) => c.method === "PUT").length).toBe(1);
  });

  it("counts the seconds after a failed beat and restores when the lease runs out", async () => {
    setState("html,fast-draft,presets,draft-beat-fail");
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    // The next beat is refused: the banner counts what is left of the lease.
    expect(await screen.findByText(/Trying it on the lights, expiring in \d+s\./, {}, { timeout: 3000 })).toBeTruthy();
    // The lease runs out; the daemon puts the previous effect back by itself and the banner goes.
    await waitFor(() => expect(document.querySelector(".eff-draft")).toBeNull(), { timeout: 6000 });
    setState("html,fast-draft,presets");
  });

  it("says so and offers Retry when a Stop cannot restore the previous effect", async () => {
    setState("html,fast-draft,presets,draft-stop-fail");
    await openEditor();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(
      await screen.findByText("The previous effect could not be restored.", {}, { timeout: 3000 }),
    ).toBeTruthy();
    // Retry sends the DELETE again, and this time it lands.
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(document.querySelector(".eff-draft")).toBeNull(), { timeout: 3000 });
    expect(draftCalls().filter((c) => c.method === "DELETE").length).toBeGreaterThanOrEqual(2);
    setState("html,fast-draft,presets");
  });

  it("stops a running draft when the saved effect cannot start", async () => {
    setState("html,fast-draft,presets,activate-fail");
    await openEditor();
    await replaceSource(EDITED);
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    draftCalls().length = 0;
    await act(async () => markSamplePlaying());
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // Saved, but it did not start: the lights go back rather than keeping the draft behind a
    // cleared banner.
    expect(await screen.findByText(/is saved, but it did not start/, {}, { timeout: 4000 })).toBeTruthy();
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 3000 });
    await waitFor(() => expect(draftCalls().some((c) => c.method === "DELETE")).toBe(true), { timeout: 3000 });
    await act(async () => {
      const status = await api.draft();
      expect(status.active).toBe(false);
    });
    setState("html,fast-draft,presets");
  });

  it("keeps the banner in its restore-error state when the draft cannot be stopped", async () => {
    setState("html,fast-draft,presets,activate-fail,draft-stop-fail");
    await openEditor("Edited sample");
    await replaceSource(EDITED);
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    await act(async () => markSamplePlaying());
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    // The save landed, the activate failed, and the Stop that would put the lights back failed
    // too: the editor stays, with the banner asking for the Retry that settles it.
    expect(
      await screen.findByText("The previous effect could not be restored.", {}, { timeout: 5000 }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(screen.getByTestId("effect-editor")).toBeTruthy();
    // The file is saved: the editor's own line says so, and never that it could not be saved (#235).
    expect(screen.getByText(/^Saved, but it did not start: /)).toBeTruthy();
    expect(screen.queryByText(/could not be saved/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    // The retry stops the draft, and the saved-but-not-started effect is reported and closed.
    expect(
      await screen.findByText(/^Edited sample is saved, but it did not start/, {}, { timeout: 5000 }),
    ).toBeTruthy();
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 4000 });
    await act(async () => {
      const status = await api.draft();
      expect(status.active).toBe(false);
    });
    setState("html,fast-draft,presets");
  });

  it("reports a saved effect that did not start as saved, never as a failed save", async () => {
    setState("html,fast-draft,presets,activate-fail");
    await openEditor("Edited sample");
    // The effect is playing on a group, so Save tries to reload it there and that start is refused.
    await act(async () => markSamplePlaying());
    // No draft is running: the header's Save writes the file, and the activation is refused.
    await replaceSource(`${EDITED}
<!-- saved, not started -->`);
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText(/^Edited sample is saved, but it did not start/, {}, { timeout: 5000 })).toBeTruthy();
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 3000 });
    expect(screen.queryByText(/could not be saved/)).toBeNull();
    // The effect is in the library to start from, with its own Activate.
    expect(screen.getByRole("button", { name: "Edited sample" })).toBeTruthy();
    setState("html,fast-draft,presets");
  });

  it("saves through the import route and ends the draft without starting the effect on every group", async () => {
    // The failed-activate test before this one saved the file under the new title.
    await openEditor("Edited sample");
    await replaceSource(EDITED);
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await screen.findByText("Trying it on the lights.");
    const imports = ((globalThis as { __imports?: { file_name: string; replace: boolean }[] }).__imports ??= []);
    imports.length = 0;
    // Save from the banner, as the banner offers.
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("effect-editor")).toBeNull(), { timeout: 3000 });
    // The library has it, under the title the file declares.
    expect(await screen.findByRole("button", { name: "Edited sample" })).toBeTruthy();
    // An effect that is already on disk is saved over itself: replace is asked up front.
    expect(imports.map((call) => call.replace)).toEqual([true]);
    expect(imports[0]?.file_name).toBe("fixture-sample.html");
    // A save starts an effect only where it already plays; this one played nowhere, so the
    // lights kept what they had.
    expect(getSnap().status?.active_effects?.[0]).not.toBe("html:fixture-sample");
    // The save ended the draft, so nothing is left on the lights.
    await act(async () => {
      const status = await api.draft();
      expect(status.active).toBe(false);
    });
  });

});
