import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EffectsView } from "@/views/EffectsView";
import { ApiFailure } from "@/lib/errors";
import { patchSnap } from "@/lib/store";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Issue #1165: one-file Stack Pack export and import in the editor.

const { api, notify, downloadTextFile } = vi.hoisted(() => ({
  api: {
    effect: vi.fn(),
    effectThumbnail: vi.fn(),
    stack: vi.fn(),
    exportStack: vi.fn(),
    importStack: vi.fn(),
  },
  notify: vi.fn(),
  downloadTextFile: vi.fn(),
}));

vi.mock("@/lib/download", () => ({ downloadTextFile }));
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

const PACK = {
  format: "canvas-rgb-stack",
  format_version: 1,
  stack: {
    id: "stack:Ocean glow",
    layers: [
      {
        id: "l1",
        name: "Waves",
        effect: "html:ocean",
        props: {},
        area: { kind: "canvas" as const },
        blend: "normal" as const,
        opacity: 100,
        visible: true,
      },
    ],
  },
  effects: [{ file_name: "ocean.html", html: "<title>Ocean</title><script></script>" }],
  presets: {},
};

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  notify.mockReset();
  downloadTextFile.mockReset();
  api.effect.mockResolvedValue({
    schema: {
      id: "stack:Sunset glow",
      name: "Sunset glow",
      description: "Layered look",
      needs: { screen: false, audio: false },
      properties: [],
      presets: [],
    },
    props: {},
    user_presets: [],
    favorite: false,
  });
  api.effectThumbnail.mockResolvedValue(new ArrayBuffer(0));
  api.stack.mockResolvedValue({
    stack: { id: "stack:Sunset glow", rev: 1, layers: [] },
    layers: [],
  });
  patchSnap({
    effects: [
      {
        id: "stack:Sunset glow",
        name: "Sunset glow",
        description: "Layered look",
        needs: { screen: false, audio: false },
        favorite: false,
        kind: "canvas",
      },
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

function dropPack(container: HTMLElement, text: string, name = "ocean.canvas-stack.json") {
  const file = new File([text], name, { type: "application/json" });
  Object.defineProperty(file, "text", { value: async () => text });
  fireEvent.drop(container.querySelector(".rd-effects")!, { dataTransfer: { files: [file] } });
}

describe("Stack Pack export and import", () => {
  it("exports a selected stack as a .canvas-stack.json download", async () => {
    api.exportStack.mockResolvedValue(PACK);
    open();
    const btn = await screen.findByRole("button", { name: "Export" });
    fireEvent.click(btn);
    await waitFor(() => expect(downloadTextFile).toHaveBeenCalledTimes(1));
    expect(api.exportStack).toHaveBeenCalledWith("stack:Sunset glow");
    expect(downloadTextFile).toHaveBeenCalledWith(
      "Sunset glow.canvas-stack.json",
      expect.stringContaining('"canvas-rgb-stack"'),
      "application/json;charset=utf-8",
    );
    expect(notify).toHaveBeenCalledWith(expect.stringContaining("Your effects in it: ocean.html."));
  });

  it("refuses a file that is too large without reading it", async () => {
    const { container } = open();
    const text = vi.fn(async () => "{}");
    const file = new File(["{}"], "big.canvas-stack.json", { type: "application/json" });
    Object.defineProperty(file, "size", { value: 4 * 1024 * 1024 + 1 });
    Object.defineProperty(file, "text", { value: text });
    fireEvent.drop(container.querySelector(".rd-effects")!, { dataTransfer: { files: [file] } });
    expect(await screen.findByText(/too large to be a stack file/)).toBeTruthy();
    expect(text).not.toHaveBeenCalled();
  });

  it("previews a dropped .canvas-stack.json via dry-run and saves only on Import", async () => {
    api.importStack
      .mockResolvedValueOnce({
        stack_id: "stack:Ocean glow",
        stack_name: "Ocean glow",
        layer_count: 1,
        saved: false,
        stack_clash: false,
        imported_effects: ["ocean.html"],
        reused_effects: [],
        renamed_effects: {},
        effect_clashes: [],
        missing_areas: [],
        warnings: [],
      })
      .mockResolvedValueOnce({
        stack_id: "stack:Ocean glow",
        stack_name: "Ocean glow",
        layer_count: 1,
        saved: true,
        stack_clash: false,
        imported_effects: ["ocean.html"],
        reused_effects: [],
        renamed_effects: {},
        effect_clashes: [],
        missing_areas: [],
        warnings: [],
      });

    const { container } = open();
    dropPack(container, JSON.stringify(PACK));

    expect(await screen.findByTestId("stack-pack-preview")).toBeTruthy();
    expect(api.importStack).toHaveBeenCalledTimes(1);
    expect(api.importStack.mock.calls[0]?.[1]).toBe(true);

    fireEvent.click(document.querySelector<HTMLElement>('button[data-access-key="i"]')!);
    await waitFor(() => expect(screen.queryByTestId("stack-pack-preview")).toBeNull());
    expect(api.importStack).toHaveBeenCalledTimes(2);
    expect(api.importStack.mock.calls[1]?.[1]).toBeUndefined();
  });

  it("shows taken stack and effect names with suggested renames, never replacing silently", async () => {
    api.importStack
      .mockResolvedValueOnce({
        stack_id: "stack:Sunset glow",
        stack_name: "Sunset glow",
        layer_count: 1,
        saved: false,
        stack_clash: true,
        suggested_stack_name: "Sunset glow 2",
        imported_effects: ["ocean.html"],
        reused_effects: [],
        renamed_effects: {},
        effect_clashes: [
          {
            file_name: "ocean.html",
            title: "Ocean",
            reason: "An effect is already called Ocean.",
            suggested_name: "Ocean 2",
            can_replace: true,
          },
        ],
        missing_areas: [],
        warnings: [],
      })
      .mockResolvedValueOnce({
        stack_id: "stack:Sunset Copy",
        stack_name: "Sunset Copy",
        layer_count: 1,
        saved: true,
        stack_clash: false,
        imported_effects: ["ocean-alt.html"],
        reused_effects: [],
        renamed_effects: { "ocean.html": "ocean-alt.html" },
        effect_clashes: [],
        missing_areas: [],
        warnings: [],
      });

    const { container } = open();
    dropPack(container, JSON.stringify(PACK));

    expect(await screen.findByText(/A stack named.*Sunset glow.*already exists/i)).toBeTruthy();
    const stackField = screen.getByLabelText("Stack name") as HTMLInputElement;
    const effField = screen.getByLabelText("Name for ocean.html") as HTMLInputElement;
    expect(stackField.value).toBe("Sunset glow 2");
    expect(effField.value).toBe("Ocean 2");

    fireEvent.change(stackField, { target: { value: "Sunset Copy" } });
    fireEvent.change(effField, { target: { value: "Ocean Alt" } });
    fireEvent.click(document.querySelector<HTMLElement>('button[data-access-key="i"]')!);

    await waitFor(() => expect(api.importStack).toHaveBeenCalledTimes(2));
    expect(api.importStack.mock.calls[1]?.[0]).toMatchObject({
      rename_to: "Sunset Copy",
      replace_stack: false,
      rename_effects: { "ocean.html": "Ocean Alt" },
      replace_effects: false,
    });
  });

  it("lets the person choose whole canvas or unassigned for missing device areas", async () => {
    api.importStack.mockResolvedValueOnce({
      stack_id: "stack:Keys glow",
      stack_name: "Keys glow",
      layer_count: 1,
      saved: false,
      stack_clash: false,
      imported_effects: [],
      reused_effects: [],
      renamed_effects: {},
      effect_clashes: [],
      missing_areas: [
        {
          layer_id: "l1",
          layer_name: "Keys",
          area_kind: "device",
          device_kind: "keyboard",
        },
      ],
      warnings: [],
    });

    const { container } = open();
    dropPack(container, JSON.stringify(PACK));

    expect(await screen.findByText(/Keys targets a keyboard that is not on this PC/i)).toBeTruthy();
    const keepBtn = screen.getByRole("button", { name: "Keep unassigned" });
    fireEvent.click(keepBtn);
    expect(keepBtn.getAttribute("aria-pressed")).toBe("true");
  });

  it("shows a refused file message and renders hostile strings as text only", async () => {
    const xss = '<img src=x onerror="window.__xss=1">';
    api.importStack.mockResolvedValueOnce({
      stack_id: `stack:${xss}`,
      stack_name: xss,
      layer_count: 1,
      saved: false,
      stack_clash: false,
      imported_effects: [],
      reused_effects: [],
      renamed_effects: {},
      effect_clashes: [],
      missing_areas: [
        { layer_id: "l1", layer_name: xss, area_kind: "device", device_kind: "keyboard" },
      ],
      warnings: [],
    });
    const { container } = open();
    dropPack(container, JSON.stringify(PACK));
    expect(await screen.findByTestId("stack-pack-preview")).toBeTruthy();
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByTestId("stack-pack-preview").textContent).toContain(xss);

    fireEvent.click(screen.getByRole("button", { name: /Cancel/ }));
    api.importStack.mockRejectedValueOnce(
      new ApiFailure(422, "validation", "This stack file was saved by a newer version of canvas-rgb (format 2); update canvas-rgb to open it."),
    );
    dropPack(container, JSON.stringify(PACK));
    expect(await screen.findByText(/saved by a newer version of canvas-rgb/i)).toBeTruthy();
  });
});
