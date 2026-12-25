import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectEditor, type EditorTarget } from "@/views/effects/EffectEditor";
import type { DraftRequest } from "@/proto/DraftRequest";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { EffectPreviewResponse } from "@/proto/EffectPreviewResponse";

// #917 (A-121, A-250): the code editor's draft on the lights. Opening the editor must not adopt
// another window's stack or pattern draft and beat over it; an HTML draft it adopts or starts
// carries its epoch and sequence, so the daemon can order two windows; a PUT the daemon answers
// `applied: false` ends this window's say, and a Stop that ends nothing says so.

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

function target(): EditorTarget {
  return {
    id: null,
    name: "Sample",
    fileName: "sample.html",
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
    presets: [],
    userPresets: [],
  };
}

function editor() {
  return render(<EffectEditor target={target()} onClose={() => {}} onSaved={() => {}} />);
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

  it("adopts an HTML draft with no epoch yet, then beats with its own epoch and sequence", async () => {
    api.draft.mockResolvedValue(running());
    editor();
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(1));
    const first = api.putDraft.mock.calls[0]?.[0] as DraftRequest;
    expect(first.epoch).toMatch(/^[0-9a-f]{16}$/);
    expect(first.seq).toBe(1);
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(2));
    const second = api.putDraft.mock.calls[1]?.[0] as DraftRequest;
    expect(second.epoch).toBe(first.epoch);
    expect(second.seq).toBe(2);
  });

  it("adopts an HTML draft's epoch and continues its sequence", async () => {
    api.draft.mockResolvedValue(running({ epoch: "aaaaaaaaaaaaaaaa", seq: 7 }));
    editor();
    await waitFor(() => expect(api.putDraft).toHaveBeenCalledTimes(1));
    const first = api.putDraft.mock.calls[0]?.[0] as DraftRequest;
    expect(first.epoch).toBe("aaaaaaaaaaaaaaaa");
    expect(first.seq).toBe(8);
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
    api.draft.mockResolvedValue(running());
    api.deleteDraft.mockResolvedValue({
      active: true,
      props: {},
      lease_remaining_ms: 15_000,
      heartbeat_ms: 100,
      lease_ms: 15_000,
      applied: false,
    });
    editor();
    expect(await screen.findByText("Trying it on the lights.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(
      await screen.findByText("Another window has the lights now; this window's Stop ended nothing."),
    ).toBeTruthy();
    const epoch = (api.putDraft.mock.calls[0]?.[0] as DraftRequest | undefined)?.epoch;
    if (epoch !== undefined) expect(api.deleteDraft).toHaveBeenCalledWith(epoch);
  });
});
