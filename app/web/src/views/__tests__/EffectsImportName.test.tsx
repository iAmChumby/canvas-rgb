import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { ApiFailure } from "@/lib/errors";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Issue #1137: a file under a name another effect has is not imported over it. The page says so
// and takes another name right there, for the Import button and for a dropped file alike.

const { api } = vi.hoisted(() => ({
  api: { effect: vi.fn(), effectThumbnail: vi.fn(), importEffect: vi.fn(), inspectEffect: vi.fn() },
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/store")>()),
  refreshAll: () => Promise.resolve(),
}));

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

afterEach(cleanup);

const SUMMARY = { description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" as const };
const TAKEN = () => new ApiFailure(409, "name_taken", "An effect is already called Ink Drop.");
const HTML = "<title>Ink Drop</title><script></script>";

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.effect.mockRejectedValue(new Error("no detail"));
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  api.inspectEffect.mockResolvedValue({ ok: true, diagnostics: [], omitted: 0, fixes: [] });
  patchSnap({
    effects: [
      { id: "html:ink-drop", name: "Ink Drop", ...SUMMARY },
      // The first number is taken too, so the field offers the next one.
      { id: "html:ink-drop-2", name: "Ink Drop 2", ...SUMMARY },
    ],
    effectsError: null,
  });
});

const file = () => new File([HTML], "ink-drop.html", { type: "text/html" });

function open() {
  return render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <EffectsView />
    </StripSlotsProvider>,
  );
}

function drop(container: HTMLElement) {
  fireEvent.drop(container.querySelector(".rd-effects")!, { dataTransfer: { files: [file()] } });
}

describe("importing a file under a taken name", () => {
  it("says so, offers a free name, and imports under the one typed", async () => {
    api.importEffect.mockRejectedValueOnce(TAKEN()).mockResolvedValueOnce({
      effect: { id: "html:my-ink", name: "My Ink", ...SUMMARY },
      replaced: false,
    });
    const { container } = open();
    drop(container);

    expect(await screen.findByText("An effect is already called Ink Drop.")).toBeTruthy();
    const field = screen.getByLabelText("Name for yours") as HTMLInputElement;
    expect(field.value).toBe("Ink Drop 3");
    expect(screen.queryByText(/^Replace/)).toBeNull();

    fireEvent.change(field, { target: { value: "My Ink" } });
    fireEvent.click(document.querySelector<HTMLElement>('button[data-access-key="i"]')!);

    await waitFor(() => expect(screen.queryByLabelText("Name for yours")).toBeNull());
    expect(api.importEffect).toHaveBeenLastCalledWith({ file_name: "ink-drop.html", html: HTML, replace: false, name: "My Ink" });
  });

  it("keeps the field when the typed name is taken too, and Cancel imports nothing", async () => {
    api.importEffect
      .mockRejectedValueOnce(TAKEN())
      .mockRejectedValueOnce(new ApiFailure(409, "name_taken", "An effect is already called Solid."));
    const { container } = open();
    drop(container);
    const field = await screen.findByLabelText("Name for yours");

    fireEvent.change(field, { target: { value: "Solid" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await screen.findByText("An effect is already called Solid.")).toBeTruthy();
    expect((screen.getByLabelText("Name for yours") as HTMLInputElement).value).toBe("Solid");

    fireEvent.click(screen.getByRole("button", { name: /Cancel/ }));
    expect(screen.queryByLabelText("Name for yours")).toBeNull();
    expect(api.importEffect).toHaveBeenCalledTimes(2);
  });

  it("shows a parse error outside the rename field, and keeps the field for a bad name", async () => {
    api.importEffect
      .mockRejectedValueOnce(TAKEN())
      .mockRejectedValueOnce(new ApiFailure(422, "validation", "the name needs at least one English letter or digit"))
      .mockRejectedValueOnce(new ApiFailure(422, "validation", "the effect does not parse: parse: effect check has no script"));
    const { container } = open();
    drop(container);
    const field = await screen.findByLabelText("Name for yours");

    fireEvent.change(field, { target: { value: "!!!" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await screen.findByText("the name needs at least one English letter or digit")).toBeTruthy();
    expect(screen.getByLabelText("Name for yours")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Name for yours"), { target: { value: "My Broken Ink" } });
    fireEvent.keyDown(screen.getByLabelText("Name for yours"), { key: "Enter" });
    expect(await screen.findByText("the effect does not parse: parse: effect check has no script")).toBeTruthy();
    expect(screen.queryByLabelText("Name for yours")).toBeNull();
  });
});
