import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "@/lib/errors";
import { StackStage } from "@/views/effects/StackStage";
import type { StackLayer } from "@/proto/StackLayer";

// #920 A-279: a preview that failed to start left the stage canvas aria-busy, waiting for a
// first frame that would never come, beside the error line that already said it stopped. A
// failed preview ends the wait the way a refused feed does; a live preview still waits.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("@/lib/stackPreview", () => ({
  startStackPreview: vi.fn(),
  stopStackPreview: vi.fn(),
  setStackPreviewStack: vi.fn(),
  onStackFrame: () => () => undefined,
  onStackPreviewFeed: () => () => undefined,
}));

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

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const layer = {
  id: "l1",
  name: "Heat",
  effect: "fire",
  props: {},
  blend: "add",
  opacity: 70,
  visible: true,
  area: { kind: "rect", x: 16, y: 150, width: 110, height: 46 },
} as unknown as StackLayer;

const noop = () => undefined;

function stage(previewError: ApiFailure | null) {
  return render(
    <StackStage
      draft={{ id: "stack:T", layers: [layer] }}
      canvas={null}
      devices={null}
      pickedLayer={null}
      parts={false}
      onParts={noop}
      onSelect={noop}
      onAreaChange={noop}
      onAreaChangeEnd={noop}
      onDragActive={noop}
      onDelete={noop}
      onDuplicate={noop}
      onMakeRect={noop}
      drag={{ source: null, start: null, over: null, target: null, at: null, lift: null } as never}
      dragWords={null}
      schema={null}
      onPropChange={noop}
      onPropChangeEnd={noop}
      previewApplied={0}
      previewError={previewError}
      draftError={null}
      feedProblem={null}
      previewTaken={false}
      onRetakePreview={noop}
      onDismissPreviewTaken={noop}
      onRetryPreview={noop}
      count={1}
      fpsTarget={30}
      htmlBudget={33}
      html={0}
      draftState="off"
      expiresIn={0}
      startDraft={noop}
      stopDraft={noop}
      onLights={null}
    />,
  );
}

const canvas = (container: HTMLElement) => container.querySelector(".rd-canvas canvas") as HTMLCanvasElement;

describe("the stage wait when the preview fails (#920 A-279)", () => {
  it("a failed preview ends the wait: no aria-busy, no Loading chip beyond the delay", async () => {
    const { container } = stage(new ApiFailure(503, "unavailable", "the preview could not start"));
    expect(canvas(container).getAttribute("aria-busy")).toBeNull();
    expect(canvas(container).dataset.wait).toBe("failed");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(canvas(container).getAttribute("aria-busy")).toBeNull();
    expect(canvas(container).dataset.wait).toBe("failed");
    expect(container.textContent).toContain("The preview stopped:");
  });

  it("with no failure the canvas still waits for its first frame", () => {
    const { container } = stage(null);
    expect(canvas(container).getAttribute("aria-busy")).toBe("true");
    expect(canvas(container).dataset.wait).toBe("held");
  });
});
