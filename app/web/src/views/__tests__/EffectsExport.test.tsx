import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { ApiFailure } from "@/lib/errors";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Issue #1138: every HTML effect has an Export button that saves its own .html file. The file is
// the saved one, and unsaved code the editor kept is named, never left out without a word.

const { api, notify } = vi.hoisted(() => ({
  api: { effect: vi.fn(), effectThumbnail: vi.fn(), effectSource: vi.fn(), previewEffect: vi.fn(), draft: vi.fn(), deleteDraft: vi.fn() },
  notify: vi.fn(),
}));

vi.mock("@/components/Notify", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/components/Notify")>()),
  notify,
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

const SOURCE = "<title>Ink Drop</title>\n<script>// résumé ✓</script>\n";
const SUMMARY = { description: "", needs: { screen: false, audio: false }, favorite: false, kind: "canvas" as const };

const downloads: { name: string; blob: Blob }[] = [];
let made: Blob;

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  notify.mockReset();
  downloads.length = 0;
  window.localStorage.clear();
  URL.createObjectURL = (blob: Blob | MediaSource) => {
    made = blob as Blob;
    return "blob:export";
  };
  URL.revokeObjectURL = () => {};
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
    downloads.push({ name: this.download, blob: made });
  });
  api.effect.mockImplementation((id: string) =>
    Promise.resolve({
      schema: { id, name: "Ink Drop", description: "", kind: "canvas", needs: SUMMARY.needs, properties: [], presets: [] },
      props: {},
      user_presets: [],
      favorite: false,
    }),
  );
  // The editor asks for these when it opens; this file is not about their answers.
  for (const fn of [api.previewEffect, api.draft, api.deleteDraft]) fn.mockReturnValue(new Promise(() => {}));
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  api.effectSource.mockResolvedValue({ source: SOURCE, file_name: "ink-drop.html" });
});

async function open(id: string) {
  patchSnap({ effects: [{ id, name: "Ink Drop", ...SUMMARY }], effectsError: null });
  render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <EffectsView />
    </StripSlotsProvider>,
  );
  await waitFor(() => expect(api.effect).toHaveBeenCalledWith(id));
}

const button = () => screen.findByRole("button", { name: "Export" });

describe("exporting an effect", () => {
  it.each(["html:ink-drop", "html:my-effect"])("saves %s's file, byte for byte, under its name", async (id) => {
    await open(id);
    fireEvent.click(await button());
    await waitFor(() => expect(downloads).toHaveLength(1));
    expect(api.effectSource).toHaveBeenCalledWith(id);
    expect(downloads[0]!.name).toBe("ink-drop.html");
    expect(await downloads[0]!.blob.text()).toBe(SOURCE);
    expect(notify).toHaveBeenCalledWith("Exported ink-drop.html");
  });

  it("says that unsaved code the editor kept is not in the file", async () => {
    window.localStorage.setItem("canvas-rgb.effect-draft.html:my-effect", JSON.stringify({ source: "newer", at: Date.now() }));
    await open("html:my-effect");
    fireEvent.click(await button());
    await waitFor(() => expect(downloads).toHaveLength(1));
    expect(await downloads[0]!.blob.text()).toBe(SOURCE);
    const note = await screen.findByText(/unsaved code/);
    expect(note.getAttribute("role")).toBe("status");
    expect(note.textContent).toMatch(
      /^Exported ink-drop\.html without your unsaved code from .+\. To include it, open Edit code, recover it and save\.$/,
    );
    expect(notify).not.toHaveBeenCalled();
  });

  it("drops the warning once the editor has been opened, where the code may be saved", async () => {
    window.localStorage.setItem("canvas-rgb.effect-draft.html:my-effect", JSON.stringify({ source: "newer", at: Date.now() }));
    await open("html:my-effect");
    fireEvent.click(await button());
    await screen.findByText(/unsaved code/);
    fireEvent.click(screen.getByRole("button", { name: "Edit code" }));
    fireEvent.click(await screen.findByRole("button", { name: "Close" }));
    await button();
    expect(screen.queryByText(/without your unsaved code/)).toBeNull();
  });

  it("says when the file cannot be read, and saves nothing", async () => {
    api.effectSource.mockRejectedValue(new ApiFailure(404, "not_found", "no such effect file"));
    await open("html:my-effect");
    fireEvent.click(await button());
    expect(await screen.findByText(/Could not export this effect\./)).toBeTruthy();
    expect(downloads).toHaveLength(0);
  });

  it("is not there for a built-in that has no file", async () => {
    await open("solid");
    await screen.findByRole("heading", { name: "Ink Drop" });
    expect(screen.queryByRole("button", { name: "Export" })).toBeNull();
  });
});
