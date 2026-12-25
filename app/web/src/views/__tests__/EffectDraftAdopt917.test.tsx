import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectEditor, type EditorTarget } from "@/views/effects/EffectEditor";
import type { DraftRequest } from "@/proto/DraftRequest";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { EffectPreviewResponse } from "@/proto/EffectPreviewResponse";

// #917 (A-121, A-250), round 2: the code editor's draft on the lights. Opening the editor must
// not adopt another window's draft of any kind, only a draft this tab started for this effect
// (its epoch kept in session storage, which is what a reload needs); every Try is a new session;
// answers older than the newest request or a Stop are ignored, so with one window open the
// "Another window" sentence can never appear; a Stop that ends nothing says so.

const { api } = vi.hoisted(() => ({
  api: {
    previewEffect: vi.fn(),
    draft: vi.fn(),
    putDraft: vi.fn(),
    deleteDraft: vi.fn(),
    importEffect: vi.fn(),
    activateEffect: vi.fn(),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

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
  cleanup();
  vi.useRealTimers();
});

function running(over: Partial<DraftStatus> = {}): DraftStatus {
  return {
    active: true,
    id: "draft:0123456789abcdef",
    props: {},
    lease_remaining_ms: 15_000,
    heartbeat_ms: 100,
    lease_ms: 15_000,
    ...over,
  };
}

beforeEach(() => {
  window.sessionStorage.clear();
  for (const fn of Object.values(api)) fn.mockReset();
  api.draft.mockResolvedValue({
    active: false,
    props: {},
    lease_remaining_ms: 0,
    heartbeat_ms: 0,
    lease_ms: 0,
  });
  api.putDraft.mockImplementation(async (req: DraftRequest) =>
    running({ epoch: req.epoch, seq: req.seq, applied: true }),
  );
  api.deleteDraft.mockResolvedValue({ active: false, props: {}, lease_remaining_ms: 0, heartbeat_ms: 100, lease_ms: 15_000 });
  api.previewEffect.mockResolvedValue({
    schema: {
      id: "draft:0123456789abcdef",
      name: "Sample",
      description: "",
      needs: { screen: false, audio: false },
      properties: [],
      presets: [],
    },
    source_hash: "0123456789abcdef",
    errors: [],
    warnings: [],
    thumbnail: "",
  } satisfies EffectPreviewResponse);
});

function target(fileName = "sample.html"): EditorTarget {
  return {
    id: null,
    name: "Sample",
    fileName,
    source: "<html><body>a draft</body></html>",
    props: {},
    schema: {
      id: "html:sample",
      name: "Sample",
      description: "",
      needs: { screen: false, audio: false },
      properties: [{ key: "glow", label: "Glow", kind: { type: "bool", default: false } }],
      presets: [],
    },
    presets: [{ name: "Warm", props: { glow: { type: "bool", value: true } } }],
    userPresets: [],
  };
}

function editor(fileName?: string) {
  return render(<EffectEditor target={target(fileName)} onClose={() => {}} onSaved={() => {}} />);
}

const settle = () => act(async () => {});
const wait = (ms: number) => act(async () => { await new Promise((resolve) => setTimeout(resolve, ms)); });

describe("whose draft is on the lights (#917)", () => {
  it.each([
    ["a stack draft", "stack:morning"],
    ["a pattern draft", "draft:pattern:Fan"],
  ])("opening the editor does not adopt %s and beat over it", async (_label, id) => {
    api.draft.mockResolvedValue(running({ id }));
    editor();
    await settle();
    await wait(350);
    expect(api.putDraft).not.toHaveBeenCalled();
    expect(screen.queryByText("Trying it on the lights.")).toBeNull();
  });

  it.each([
    ["an HTML draft with no epoch", running()],
    ["another window's HTML draft", running({ epoch: "bbbbbbbbbbbbbbbb", seq: 3 })],
  ])("opening the editor does not adopt %s this tab did not start", async (_label, status) => {
    api.draft.mockResolvedValue(status);
    editor();
    await settle();
    await wait(350);
    expect(api.putDraft).not.toHaveBeenCalled();
    expect(screen.queryByText("Trying it on the lights.")).toBeNull();
  });

  it("a reload adopts this tab's own draft and continues its sequence", async () => {
    // This tab starts a draft for the effect; its epoch is the tab's own from here on.
    const first = editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    const epoch = (api.putDraft.mock.calls[0]?.[0] as DraftRequest).epoch;
    expect(epoch).toMatch(/^[0-9a-f]{16}$/);
    first.unmount();
    api.putDraft.mockClear();
    // The reload: the daemon still holds the draft (seq 7 beats in the old tab's life), and the
    // reopened editor takes exactly that session over.
    api.draft.mockResolvedValue(running({ epoch, seq: 7 }));
    editor();
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(1));
    const beat = api.putDraft.mock.calls[0]?.[0] as DraftRequest;
    expect(beat.epoch).toBe(epoch);
    expect(beat.seq).toBe(8);
  });

  it("opening a different effect does not adopt this tab's draft for the last one", async () => {
    const first = editor("sample.html");
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    const epoch = (api.putDraft.mock.calls[0]?.[0] as DraftRequest).epoch;
    first.unmount();
    api.putDraft.mockClear();
    api.draft.mockResolvedValue(running({ epoch, seq: 1 }));
    editor("other.html");
    await settle();
    await wait(350);
    expect(api.putDraft).not.toHaveBeenCalled();
    expect(screen.queryByText("Trying it on the lights.")).toBeNull();
  });

  it("a Stop before the first read settles is not undone by that read", async () => {
    let resolveRead: (status: DraftStatus) => void = () => {};
    api.draft.mockImplementation(() => new Promise<DraftStatus>((resolve) => { resolveRead = resolve; }));
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(api.deleteDraft).toHaveBeenCalledTimes(1));
    // The read from before the Stop lands now: it must not restart the beats.
    await act(async () => { resolveRead(running()); });
    await wait(350);
    expect(api.putDraft).toHaveBeenCalledTimes(1);
  });

  it("a superseded first PUT ends the say and says so in one sentence", async () => {
    api.putDraft.mockResolvedValue(running({ applied: false }));
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText(/Another window has the lights now/)).toBeTruthy();
    await wait(350);
    expect(api.putDraft).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Trying it on the lights.")).toBeNull();
  });

  it("a Stop the daemon says ended nothing says so, with this window's epoch", async () => {
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    const epoch = (api.putDraft.mock.calls[0]?.[0] as DraftRequest).epoch;
    api.deleteDraft.mockResolvedValue({
      active: true,
      props: {},
      lease_remaining_ms: 15_000,
      heartbeat_ms: 100,
      lease_ms: 15_000,
      applied: false,
    });
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(
      await screen.findByText("Another window has the lights now; this window's Stop ended nothing."),
    ).toBeTruthy();
    expect(api.deleteDraft).toHaveBeenCalledWith(epoch);
  });

  it("a Stop while the first PUT is still building is not answered by that PUT", async () => {
    let resolvePut: (status: DraftStatus) => void = () => {};
    api.putDraft.mockImplementation(
      () => new Promise<DraftStatus>((resolve) => { resolvePut = resolve; }),
    );
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(api.deleteDraft).toHaveBeenCalledTimes(1));
    // The build lands now, superseded by the Stop: it must not speak over the Stop's answer.
    await act(async () => { resolvePut(running({ applied: false })); });
    await wait(350);
    expect(screen.queryByText(/Another window has the lights now/)).toBeNull();
    expect(screen.getByRole("button", { name: "Try on the lights" })).toBeTruthy();
    expect(api.putDraft).toHaveBeenCalledTimes(1);
  });

  it("a preset pressed while a beat builds wins, and the older beat's answer is ignored", async () => {
    let resolveBeat: (status: DraftStatus) => void = () => {};
    let call = 0;
    api.putDraft.mockImplementation(async (req: DraftRequest) => {
      call += 1;
      if (call === 2) return new Promise<DraftStatus>((resolve) => { resolveBeat = resolve; });
      return running({ epoch: req.epoch, seq: req.seq, applied: true });
    });
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    // The scheduled beat (100 ms heartbeat in the mock) is on its way and held.
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(2));
    // A preset chip sends a newer PUT, which lands.
    fireEvent.click(screen.getByRole("button", { name: "Try Warm on the draft" }));
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(3));
    // The older beat now answers, dropped by the daemon: it is older than the newest request,
    // so it must not end the say, and the banner keeps beats scheduled from the preset's answer.
    await act(async () => { resolveBeat(running({ applied: false })); });
    await wait(250);
    expect(screen.queryByText(/Another window has the lights now/)).toBeNull();
    expect(screen.getByText("Trying it on the lights.")).toBeTruthy();
    // Beats continue from the preset's answer (the 100 ms mock heartbeat may already have
    // sent a fifth by the time this runs).
    await waitFor(() => expect(api.putDraft.mock.calls.length).toBeGreaterThanOrEqual(4));
  });

  it("a preset that fails while a beat builds does not end the beats", async () => {
    let resolveBeat: (status: DraftStatus) => void = () => {};
    let call = 0;
    api.putDraft.mockImplementation(async (req: DraftRequest) => {
      call += 1;
      if (call === 2) return new Promise<DraftStatus>((resolve) => { resolveBeat = resolve; });
      if (call === 3) throw new Error("the answer was lost");
      return running({ epoch: req.epoch, seq: req.seq, applied: true });
    });
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(2));
    fireEvent.click(screen.getByRole("button", { name: "Try Warm on the draft" }));
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(3));
    await act(async () => { resolveBeat(running({ applied: true })); });
    await waitFor(() => expect(api.putDraft.mock.calls.length).toBeGreaterThanOrEqual(4));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
  });

  it("a Try after losing the lights starts a new session and can take them back", async () => {
    let applied = false;
    api.putDraft.mockImplementation(async (req: DraftRequest) =>
      running({ epoch: req.epoch, seq: req.seq, applied }),
    );
    editor();
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText(/Another window has the lights now/)).toBeTruthy();
    const lost = api.putDraft.mock.calls[0]?.[0] as DraftRequest;
    // The other window is gone now; this window pressing Try again is a new try, not a beat.
    applied = true;
    fireEvent.click(screen.getByRole("button", { name: "Try on the lights" }));
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    const retry = api.putDraft.mock.calls[1]?.[0] as DraftRequest;
    expect(retry.epoch).not.toBe(lost.epoch);
    expect(retry.seq).toBe(1);
    expect(screen.queryByText(/Another window has the lights now/)).toBeNull();
  });
});
