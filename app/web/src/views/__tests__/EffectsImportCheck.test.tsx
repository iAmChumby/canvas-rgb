import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Issue #1182: pre-import check panel shows findings with line numbers, optional safe fixes
// as before/after diffs, and any name clash in one panel. Clean files import with no extra click.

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
const HTML = "<head><title>Wave</title></head><body><canvas id='c' width='320' height='200'></canvas></body><script></script>";

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.effect.mockRejectedValue(new Error("no detail"));
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  patchSnap({
    effects: [
      { id: "html:ink-drop", name: "Ink Drop", ...SUMMARY },
    ],
    effectsError: null,
  });
});

function open() {
  return render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <EffectsView />
    </StripSlotsProvider>,
  );
}

function drop(container: HTMLElement, name = "wave.html", html = HTML) {
  fireEvent.drop(container.querySelector(".rd-effects")!, {
    dataTransfer: { files: [new File([html], name, { type: "text/html" })] },
  });
}

describe("pre-import check panel (#1182)", () => {
  it("imports a clean file with no extra click", async () => {
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [], omitted: 0, fixes: [] });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container);

    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: HTML, replace: false });
  });

  it("shows findings and lets Import anyway send the original file", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: true,
      diagnostics: [
        { severity: "warning", line: 14, column: 3, code: "ctx_fill_text", kind: "missing_api", message: "Text is not drawn (line 14).", fixable: false },
        { severity: "warning", line: 18, column: 3, code: "ctx_filter", kind: "missing_api", message: "Canvas filters (such as blur) are ignored (line 18).", fixable: false },
      ],
      omitted: 0,
      fixes: [],
    });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container);

    expect(await screen.findByTestId("import-check-panel")).toBeTruthy();
    expect(screen.getByText("Text is not drawn (line 14).")).toBeTruthy();
    expect(screen.getByText("Canvas filters (such as blur) are ignored (line 18).")).toBeTruthy();
    expect(api.importEffect).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Import anyway/ }));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: HTML, replace: false });
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
  });

  it("shows safe fixes before/after and sends fixed_html on Apply fixes and import", async () => {
    const fixedHtml = "<head><title>Wave</title></head><script>var w = 320;</script>";
    api.inspectEffect.mockResolvedValueOnce({
      ok: true,
      diagnostics: [
        { severity: "warning", line: 8, column: 9, code: "window_inner_width", kind: "fix", message: "Uses window.innerWidth; this file's canvas is 320 wide (line 8).", fixable: true },
      ],
      omitted: 0,
      fixes: [
        { line: 8, label: "Use the canvas width (320)", before: "var w = window.innerWidth;", after: "var w = 320;" },
      ],
      fixed_html: fixedHtml,
    });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container);

    expect(await screen.findByText("- var w = window.innerWidth;")).toBeTruthy();
    expect(screen.getByText("+ var w = 320;")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Apply fixes and import/ }));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: fixedHtml, replace: false });
  });

  it("combines findings and a name clash in one panel", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: true,
      diagnostics: [
        { severity: "warning", line: 12, column: 3, code: "ctx_fill_text", kind: "missing_api", message: "Text is not drawn (line 12).", fixable: false },
      ],
      omitted: 0,
      fixes: [],
      clash: { kind: "name_taken", message: "An effect is already called Ink Drop." },
    });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:my-ink", name: "My Ink", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container, "ink-drop.html", "<title>Ink Drop</title><script>ctx.fillText('a',0,0)</script>");

    expect(await screen.findAllByTestId("import-check-panel")).toHaveLength(1);
    expect(document.querySelectorAll(".import-note")).toHaveLength(1);
    expect(screen.getByText("Text is not drawn (line 12).")).toBeTruthy();
    expect(screen.getByText("An effect is already called Ink Drop.")).toBeTruthy();

    const field = screen.getByLabelText("Name for yours") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "My Ink" } });
    fireEvent.click(screen.getByRole("button", { name: /^Import$/ }));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.importEffect).toHaveBeenCalledWith({
      file_name: "ink-drop.html",
      html: "<title>Ink Drop</title><script>ctx.fillText('a',0,0)</script>",
      replace: false,
      name: "My Ink",
    });
  });

  it("Cancel button and Escape both close the panel without importing", async () => {
    api.inspectEffect.mockResolvedValue({
      ok: true,
      diagnostics: [
        { severity: "warning", line: 5, column: 1, code: "fetch", kind: "missing_api", message: "Network requests with fetch are not available (line 5).", fixable: false },
      ],
      omitted: 0,
      fixes: [],
    });
    const { container } = open();
    drop(container);

    const panel = await screen.findByTestId("import-check-panel");
    fireEvent.click(screen.getByRole("button", { name: /Cancel/ }));
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
    expect(api.importEffect).not.toHaveBeenCalled();

    drop(container);
    const panelAgain = await screen.findByTestId("import-check-panel");
    fireEvent.keyDown(panelAgain, { key: "Escape" });
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
    expect(api.importEffect).not.toHaveBeenCalled();
    expect(panel).not.toBeNull();
  });

  it("hides Import anyway when the file failed to load", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: false,
      diagnostics: [
        { severity: "error", line: 3, column: 1, code: "load_error", kind: "syntax", message: "line 3, col 1: SyntaxError: unexpected token", fixable: false },
      ],
      omitted: 0,
      fixes: [],
    });
    const { container } = open();
    drop(container);

    expect(await screen.findByText("line 3, col 1: SyntaxError: unexpected token")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Import anyway/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Cancel/ })).toBeTruthy();
  });

  it("shows Replace for an existing file clash and 'and N more' when capped", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: true,
      diagnostics: [
        { severity: "warning", line: 4, column: 1, code: "local_storage", kind: "missing_api", message: "Saved browser storage (localStorage) is not available (line 4).", fixable: false },
      ],
      omitted: 15,
      fixes: [],
      clash: { kind: "file_exists", message: "wave.html is already installed." },
    });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: true });
    const { container } = open();
    drop(container);

    expect(await screen.findByText("and 15 more")).toBeTruthy();
    expect(screen.getByText("wave.html is already installed.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Replace/ }));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: HTML, replace: true });
  });
});
