// Two layout faults of the stack builder. jsdom does no layout, so these read the stylesheets; the
// pixels were measured in a real browser (.build/screens/797/, gitignored, in the main checkout).

import { cleanup, render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/endpoints", () => ({ api: {} }));

import { LayerList } from "@/views/effects/LayerList";
import type { StackLayer } from "@/proto/StackLayer";

const read = (file: string) =>
  readFileSync(resolve(process.cwd(), file), "utf8").replace(/\r\n/g, "\n").replace(/\/\*[\s\S]*?\*\//g, "");
const app = read("src/styles/app.css");
const presets = read("src/styles/presets.css");

/** The body of the first rule whose selector list is exactly `selector`. */
const rule = (css: string, selector: string) =>
  [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].find((m) => m[1]!.trim().replace(/\s+/g, " ") === selector)?.[2] ?? "";

describe("a layer row's keys", () => {
  it("wrap as one group under the name, in a row that is never squashed", () => {
    // Eight things in a five-column grid put the move and hide keys on the next row's name.
    expect(rule(app, ".layer-row")).toContain("flex-wrap: wrap");
    expect(rule(app, ".layer-row")).toContain("flex: none");
    expect(rule(app, ".layer-keys")).toContain("margin-left: auto");
  });
});

describe("the Preset name field", () => {
  it("takes its width from the label that holds it", () => {
    // `width: 0` inside a column drew the field as its own padding, 26 px.
    expect(presets).not.toMatch(/\.preset-save \.name-field\s*[,{]/);
    expect(rule(app, ".preset-save .layer-field")).toContain("flex: 1 1 auto");
  });
});

describe("the layer row's rules", () => {
  beforeAll(() => {
    globalThis.IntersectionObserver = class {
      observe() {}
      disconnect() {}
    } as unknown as typeof IntersectionObserver;
  });
  afterEach(() => cleanup());

  it("each match something in a drawn row", () => {
    const layer = (id: string, over: Partial<StackLayer>) =>
      ({ id, name: id, effect: "rain", blend: "normal", opacity: 100, visible: true, area: { type: "all" }, props: {}, mask: null, ...over }) as unknown as StackLayer;
    const noop = () => undefined;
    const { container } = render(
      <div className="rd-stacks-phone rd-layers">
        <LayerList
          layers={[layer("a", {}), layer("b", { mask: { effect: "fire" } as unknown as StackLayer["mask"], visible: false })]}
          picked="a"
          statuses={{ a: { status: "faulted", last_ms: 0 } as never }}
          schemas={{}}
          effects={null}
          canvas={null}
          devices={null}
          drag={{ source: null, target: null } as never}
          isLifted={() => false}
          insertAt={null}
          renaming={null}
          renameText=""
          renameProblem={null}
          onPick={noop}
          onGripDown={noop}
          onGripKey={noop}
          onReorder={noop}
          onToggleVisible={noop}
          onBeginRename={noop}
          onRenameText={noop}
          onRenameCommit={noop}
          onRenameEscape={noop}
          onRemoveMask={noop}
          onOpenMaskPicker={noop}
        />
      </div>,
    );
    const selectors = [...app.matchAll(/([^{}]+)\{/g)]
      .flatMap((m) => m[1]!.split(","))
      .map((part) => part.trim())
      .filter((part) => /\.layer-(row|keys)/.test(part) && !part.startsWith("@"));
    expect(selectors.length).toBeGreaterThan(10);
    // States and pseudo parts are dropped: the question is whether the structure is there.
    const dead = selectors.filter((part) => !container.parentElement!.querySelector(part.replace(/::?[a-z-]+(\([^)]*\))?|\[[^\]]*\]/g, "")));
    expect(dead).toEqual([]);
  });
});
