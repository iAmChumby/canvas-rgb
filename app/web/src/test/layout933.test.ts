import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

// #933 layout contracts that settled in the CSS alone (the pictures are the probe's): each rule
// is the one whose absence showed the fault, read back so the collision or shrink cannot return.

const SRC = resolve(process.cwd(), "src");
const read = (name: string) => readFileSync(join(SRC, name), "utf8");

/** The declaration block of one class selector, comments stripped. */
function block(css: string, selector: string): string {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const at = text.indexOf(`${selector} {`);
  if (at < 0) return "";
  return text.slice(at, text.indexOf("}", at));
}

describe("layout contracts (#933)", () => {
  it("chain: the header bar and the run strip are different classes (A-001)", () => {
    const css = read("views/chain/chain.module.css");
    const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(plain.match(/(^|\n)\.bar \{/g)).toHaveLength(1);
    expect(block(css, ".runBar")).toContain("flex: 1 1 auto");
    expect(block(css, ".bar")).toContain("border-bottom");
  });

  it("chain: the colour chip takes its 12px size (A-219)", () => {
    expect(block(read("views/chain/chain.module.css"), ".chip")).toContain("display: block");
  });

  it("scenes: the group preview strip does not shrink away (A-033)", () => {
    expect(block(read("views/scenes/scenes.module.css"), ".sheetRun")).toContain("flex: none");
  });

  it("patterns: the LED-order keys sit in the band above the surface, not over its foot (A-015/A-106)", () => {
    // The stepper bar is lifted out of the surface's foot (`bottom: 0` in LedOrderControl's own
    // CSS) into the stage's top band, so no key lies over a dot and the dots keep the full height.
    const stepper = block(read("views/patterns/patterns.module.css"), ".ledOrderOverlay .orderStepper");
    expect(stepper).toContain("bottom: auto");
    expect(stepper).toContain("top: calc(var(--s2) - 44px)");
    const stage = block(read("views/patterns/patterns.module.css"), ".stage");
    expect(stage).toContain("padding: 44px");
    // Every arrangement's keys sit at the band's right end (the bar's own `right: 0`): a ring's
    // thumb and arrow sit inside the ring, so no ring needs its keys moved to the left end.
    const css = read("views/patterns/patterns.module.css");
    expect(css).not.toContain("orderStepperLeft");
    expect(stepper).not.toContain("left: 0");
  });

  it("stack builder: the drop pill's fallback sits under the Whole canvas strip (A-104)", () => {
    // A target box that fills the picture leaves no room below or above for its name; the
    // inside-top fallback must clear the strip (STRIP_PX) plus its own 6px gap.
    const stage = read("views/effects/Stage.tsx");
    expect(stage).toContain("max(calc(");
    expect(stage).toContain("STRIP_PX + 6");
  });

  it("stack builder: a narrow layers panel wraps the row keys under the text (A-105)", () => {
    const css = read("styles/app.css");
    expect(block(css, ".rd-layers")).toContain("container: rd-layers / inline-size");
    const narrow = css.slice(css.indexOf("@container rd-layers"));
    expect(block(narrow, ".rd-layers .layer-row .layer-keys")).toContain("flex-basis: 100%");
    expect(narrow).toContain("content: attr(data-short)");
  });

  it("stack builder: the speed pill clears the part names when they are drawn (A-107)", () => {
    const pill = block(read("styles/app.css"), ".rd-canvas:has(> .rd-parts) .rd-speed-pill");
    expect(pill).toContain("bottom: 24px");
  });

  it("stack builder: in a short window the layers come before the library (A-109)", () => {
    const css = read("styles/app.css");
    const short = css.slice(css.indexOf("@container page (max-height: 820px)"), css.indexOf("@container page (max-height: 820px)") + 1600);
    expect(short).toContain(".rd-library-panel");
    expect(short).toContain("order: 1");
  });

  it("new effect: the copy list grows into the column instead of stopping at 240px (A-281)", () => {
    const css = read("styles/app.css");
    const list = block(css, ".eff-choose-list");
    expect(list).not.toContain("max-height: 240px");
    expect(list).toContain("flex: 1 1 auto");
    expect(list).toContain("min-height: 0");
    expect(block(css, ".eff-choose")).toContain("flex: 1 1 auto");
    expect(block(css, ".eff-choose-panel:first-of-type")).toContain("flex: 1 1 auto");
    expect(block(css, ".eff-choose-row")).toContain("flex: none");
  });

  it("new effect: the chooser thumb is sized to its 64px box (A-282)", () => {
    const thumb = block(read("styles/app.css"), ".eff-choose-thumb .thumb-sm");
    expect(thumb).toContain("width: 64px");
    expect(thumb).toContain("height: 40px");
  });

  it("scenes: the where line truncates before the device name does (A-216)", () => {
    const where = block(read("views/scenes/scenes.module.css"), ".addWhere");
    expect(where).toContain("min-width: 0");
    expect(where).toContain("text-overflow: ellipsis");
    expect(block(read("views/scenes/addDevices.module.css"), ".rowEnd")).not.toContain("flex: none");
  });
});
