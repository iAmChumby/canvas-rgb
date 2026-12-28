import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { patchSnap } from "@/lib/store";
import { ApiFailure } from "@/lib/errors";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Issue #1182: pre-import check panel shows grouped findings with line lists and any name
// clash in one panel. Files are always imported as they are; clean files import with no extra click.

const { api } = vi.hoisted(() => ({
  api: { effect: vi.fn(), effectThumbnail: vi.fn(), importEffect: vi.fn(), inspectEffect: vi.fn(), importStack: vi.fn() },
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
    effects: [{ id: "html:ink-drop", name: "Ink Drop", ...SUMMARY }],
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
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [], omitted: 0 });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container);

    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: HTML, replace: false });
  });

  it("shows grouped findings with no fix button and imports the original file", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: true,
      diagnostics: [
        { severity: "warning", lines: [12, 20, 31], more_lines: 0, column: 3, code: "text", kind: "missing_api", message: "Text is not drawn (lines 12, 20 and 31)." },
        { severity: "warning", lines: [18], more_lines: 0, column: 3, code: "ctx_filter", kind: "missing_api", message: "Canvas filters (such as blur) are ignored; the rest still draws (line 18)." },
      ],
      omitted: 0,
    });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container);

    expect(await screen.findByTestId("import-check-panel")).toBeTruthy();
    expect(screen.getByText("Text is not drawn (lines 12, 20 and 31).")).toBeTruthy();
    expect(screen.getByText("Canvas filters (such as blur) are ignored; the rest still draws (line 18).")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Apply fixes/i })).toBeNull();
    expect(api.importEffect).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Import anyway/ }));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: HTML, replace: false });
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
  });

  it("combines findings and a name clash in one panel", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: true,
      diagnostics: [
        { severity: "warning", lines: [12], more_lines: 0, column: 3, code: "text", kind: "missing_api", message: "Text is not drawn (line 12)." },
      ],
      omitted: 0,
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
        { severity: "warning", lines: [5], more_lines: 0, column: 1, code: "fetch", kind: "missing_api", message: "Network requests (fetch) are not available (line 5)." },
      ],
      omitted: 0,
    });
    const { container } = open();
    drop(container);

    await screen.findByTestId("import-check-panel");
    fireEvent.click(screen.getByRole("button", { name: /Cancel/ }));
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
    expect(api.importEffect).not.toHaveBeenCalled();

    drop(container);
    const panelAgain = await screen.findByTestId("import-check-panel");
    fireEvent.keyDown(panelAgain, { key: "Escape" });
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
    expect(api.importEffect).not.toHaveBeenCalled();
  });

  it("hides Import anyway when the file failed to load", async () => {
    api.inspectEffect.mockResolvedValueOnce({
      ok: false,
      diagnostics: [
        { severity: "error", lines: [3], more_lines: 0, column: 1, code: "load_error", kind: "syntax", message: "line 3, col 1: SyntaxError: unexpected token" },
      ],
      omitted: 0,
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
        { severity: "warning", lines: [4, 5, 6], more_lines: 41, column: 1, code: "local_storage", kind: "missing_api", message: "Saved browser storage (localStorage) is not available (lines 4, 5, 6 and 41 more)." },
      ],
      omitted: 2,
      clash: { kind: "file_exists", message: "wave.html is already installed." },
    });
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: true });
    const { container } = open();
    drop(container);

    expect(await screen.findByText("and 2 more")).toBeTruthy();
    expect(screen.getByText("wave.html is already installed.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Replace/ }));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.importEffect).toHaveBeenCalledWith({ file_name: "wave.html", html: HTML, replace: true });
  });

  const WARNING = { severity: "warning", lines: [5], more_lines: 0, column: 1, code: "fetch", kind: "missing_api", message: "Network requests (fetch) are not available (line 5)." };
  const clean = { ok: true, diagnostics: [], omitted: 0 };

  it("keeps the newest file when an older check answers late", async () => {
    let answerA: (answer: unknown) => void = () => undefined;
    api.inspectEffect.mockImplementationOnce(() => new Promise((resolve) => (answerA = resolve)));
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [WARNING], omitted: 0 });
    const { container } = open();
    drop(container, "a.html");
    await waitFor(() => expect(api.inspectEffect).toHaveBeenCalledTimes(1));
    drop(container, "b.html");
    await screen.findByTestId("import-check-panel");
    await act(async () => answerA(clean));

    expect(screen.getByTestId("import-check-panel").textContent).toContain("b.html");
    expect(api.importEffect).not.toHaveBeenCalled();
  });

  it("asks again while another check is running", async () => {
    const busy = new ApiFailure(503, "unavailable", "busy", 1);
    api.inspectEffect.mockRejectedValueOnce(busy).mockRejectedValueOnce(busy).mockResolvedValueOnce(clean);
    api.importEffect.mockResolvedValueOnce({ effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false });
    const { container } = open();
    drop(container);

    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    expect(api.inspectEffect).toHaveBeenCalledTimes(3);
  });

  it("says it is busy after a few tries", async () => {
    api.inspectEffect.mockRejectedValue(new ApiFailure(503, "unavailable", "the background service is busy", 1));
    const { container } = open();
    drop(container);

    await waitFor(() => expect(container.querySelector(".import-note")).toBeTruthy());
    expect(api.inspectEffect.mock.calls.length).toBeGreaterThan(2);
    expect(api.inspectEffect.mock.calls.length).toBeLessThan(10);
    expect(api.importEffect).not.toHaveBeenCalled();
  });

  it("Escape closes the panel a drop opened, with no click first", async () => {
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [WARNING], omitted: 0 });
    const { container } = open();
    drop(container);
    await screen.findByTestId("import-check-panel");
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
  });

  const refused = () => new ApiFailure(422, "validation", "the effects folder already holds 500 files");
  const made = { effect: { id: "html:wave", name: "Wave", ...SUMMARY }, replaced: false };

  /** A call the test answers when it chooses. */
  function held() {
    let resolve: (value: unknown) => void = () => undefined;
    let reject: (why: unknown) => void = () => undefined;
    const promise = new Promise((yes, no) => {
      resolve = yes;
      reject = no;
    });
    return { call: () => promise, resolve, reject };
  }

  const note = () => [...document.querySelectorAll(".import-note")].map((n) => n.textContent).join(" | ");

  it("keeps the refusal of one file when another one's answer arrives", async () => {
    const first = held();
    api.inspectEffect.mockResolvedValue(clean);
    api.importEffect.mockImplementationOnce(first.call).mockResolvedValueOnce(made);
    const second = held();
    const { container } = open();
    drop(container, "a.html");
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    api.inspectEffect.mockImplementationOnce(second.call);
    drop(container, "b.html");
    await act(async () => first.reject(refused()));
    await act(async () => second.resolve(clean));
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(2));

    expect(note()).toContain("a.html");
    expect(note()).toContain("the effects folder already holds 500 files");
  });

  it("keeps a refusal until it is closed or its file is picked again", async () => {
    api.inspectEffect.mockResolvedValue(clean);
    api.importEffect.mockRejectedValueOnce(refused()).mockResolvedValue(made);
    const { container } = open();
    drop(container, "a.html");
    await waitFor(() => expect(note()).toContain("a.html"));
    drop(container, "b.html");
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(2));
    expect(note()).toContain("a.html");
    drop(container, "a.html");
    await waitFor(() => expect(note()).toBe(""));

    api.importEffect.mockRejectedValueOnce(refused());
    drop(container, "c.html");
    await waitFor(() => expect(note()).toContain("c.html"));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(note()).toBe("");
  });

  it("keeps the refusal of a file whose check answers after another pick", async () => {
    const first = held();
    api.inspectEffect.mockImplementationOnce(first.call).mockResolvedValueOnce(clean);
    api.importEffect.mockResolvedValueOnce(made);
    const { container } = open();
    drop(container, "a.html");
    await waitFor(() => expect(api.inspectEffect).toHaveBeenCalledTimes(1));
    drop(container, "b.html");
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    await act(async () =>
      first.resolve({
        ok: false,
        diagnostics: [{ severity: "error", lines: [3], more_lines: 0, column: 1, code: "load_error", kind: "syntax", message: "line 3, col 1: SyntaxError: nope" }],
        omitted: 0,
      }),
    );

    expect(note()).toContain("a.html");
    expect(note()).toContain("SyntaxError: nope");
  });

  it("says nothing of an older pick of a file that was picked again", async () => {
    const first = held();
    api.inspectEffect.mockImplementationOnce(first.call).mockResolvedValue(clean);
    api.importEffect.mockResolvedValue(made);
    const { container } = open();
    drop(container, "a.html");
    await waitFor(() => expect(api.inspectEffect).toHaveBeenCalledTimes(1));
    drop(container, "a.html");
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(1));
    drop(container, "b.html");
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(2));
    await act(async () => first.reject(refused()));

    expect(note()).toBe("");
  });

  it("sends a renamed file once however often Enter is pressed", async () => {
    const sent = held();
    api.inspectEffect.mockResolvedValue(clean);
    api.importEffect
      .mockRejectedValueOnce(new ApiFailure(409, "name_taken", "Another effect is called Wave."))
      .mockImplementationOnce(sent.call)
      .mockRejectedValue(refused());
    const { container } = open();
    drop(container);
    const field = await screen.findByLabelText("Name for yours");
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(api.importEffect.mock.calls.length).toBeGreaterThan(1));
    await act(async () => sent.resolve(made));

    expect(api.importEffect).toHaveBeenCalledTimes(2);
    expect(note()).toBe("");
  });

  it("keeps the refusal shown in a panel when another file is picked", async () => {
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [WARNING], omitted: 0 }).mockResolvedValue(clean);
    api.importEffect.mockRejectedValueOnce(new ApiFailure(409, "conflict", "a.html is already installed")).mockResolvedValue(made);
    const { container } = open();
    drop(container, "a.html");
    await screen.findByTestId("import-check-panel");
    fireEvent.click(screen.getByRole("button", { name: /Import anyway/ }));
    await screen.findByText("a.html is already installed");
    drop(container, "b.html");
    await waitFor(() => expect(api.importEffect).toHaveBeenCalledTimes(2));

    expect(note()).toContain("a.html is already installed");
  });

  it("has Cancel off from Import anyway until the import lands", async () => {
    const sent = held();
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [WARNING], omitted: 0 });
    api.importEffect.mockImplementationOnce(sent.call);
    const { container } = open();
    drop(container);
    await screen.findByTestId("import-check-panel");
    fireEvent.click(screen.getByRole("button", { name: /Import anyway/ }));

    expect((screen.getByRole("button", { name: /Cancel/ }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(screen.getByTestId("import-check-panel"), { key: "Escape" });
    expect(screen.queryByTestId("import-check-panel")).toBeTruthy();
    await act(async () => sent.resolve(made));
    expect(screen.queryByTestId("import-check-panel")).toBeNull();
  });

  it("does not ask again for a file another pick replaced", async () => {
    api.inspectEffect
      .mockRejectedValueOnce(new ApiFailure(503, "unavailable", "busy", 100))
      .mockResolvedValueOnce({ ok: true, diagnostics: [WARNING], omitted: 0 })
      .mockResolvedValue(clean);
    const { container } = open();
    drop(container, "a.html");
    await waitFor(() => expect(api.inspectEffect).toHaveBeenCalledTimes(1));
    drop(container, "b.html");
    await screen.findByTestId("import-check-panel");
    await act(() => new Promise((resolve) => setTimeout(resolve, 300)));

    expect(api.inspectEffect).toHaveBeenCalledTimes(2);
    expect(api.importEffect).not.toHaveBeenCalled();
  });

  it("keeps a newer check panel when an older stack import fails", async () => {
    const sent = held();
    api.importStack
      .mockResolvedValueOnce({
        stack_id: "stack:Glow", stack_name: "Glow", layer_count: 1, saved: false, stack_clash: false,
        imported_effects: [], reused_effects: [], replaced_effects: [], added_presets: [], renamed_effects: {},
        effect_clashes: [], missing_areas: [], warnings: [],
      })
      .mockImplementationOnce(sent.call);
    api.inspectEffect.mockResolvedValueOnce({ ok: true, diagnostics: [WARNING], omitted: 0 });
    const { container } = open();
    drop(container, "glow.canvas-stack.json", JSON.stringify({ format: "canvas-rgb-stack", format_version: 1, stack: { id: "stack:Glow", layers: [] }, effects: [], presets: {} }));
    fireEvent.click(await screen.findByRole("button", { name: /^Import$/ }));
    drop(container, "b.html");
    await screen.findByTestId("import-check-panel");
    await act(async () => sent.reject(new ApiFailure(422, "validation", "the stack does not fit")));

    expect(screen.getByTestId("import-check-panel").textContent).toContain("b.html");
    expect(screen.queryByTestId("stack-pack-preview")).toBeNull();
    expect(note()).toContain("glow.canvas-stack.json");
    expect(note()).toContain("the stack does not fit");
  });
});
