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

  it("chain: the stage gives up height in a short window so the whole card fits (A-047)", () => {
    // The stage was a fixed 440px inside a card centred in the window: at 900x600 the card
    // (bar, steps, reason, stage, foot) was taller than the window and its top and foot were
    // cut off. The frame is capped at the root's height and the stage is the one part that
    // shrinks (its basis keeps the full 440px wherever there is room); the stage's own scroll
    // takes the overflow, so no step moves the card.
    const css = read("views/chain/chain.module.css");
    expect(block(css, ".root")).toContain("height: 100%");
    expect(block(css, ".frame")).toContain("max-height: 100%");
    const stage = block(css, ".chainStage");
    expect(stage).toContain("flex: 1 1 440px");
    expect(stage).toContain("min-height: 0");
    expect(stage).not.toContain("height: 440px");
    expect(block(css, ".bar")).toContain("flex: none");
    expect(block(css, ".steps")).toContain("flex: none");
    expect(block(css, ".why")).toContain("flex: none");
    expect(block(css, ".foot")).toContain("flex: none");
  });

  it("chain: the colour chip takes its 12px size (A-219)", () => {
    expect(block(read("views/chain/chain.module.css"), ".chip")).toContain("display: block");
  });

  it("scenes: the group preview strip does not shrink away (A-033)", () => {
    expect(block(read("views/scenes/scenes.module.css"), ".sheetRun")).toContain("flex: none");
  });

  it("fans: the profile dropdown is capped, and the strip swaps to it by measurement (A-050)", () => {
    const css = read("styles/app.css");
    expect(css).toContain('[data-bar-profiles="dropdown"]');
    expect(block(css, ".rd-profile-dropdown .select-trigger")).toContain("max-width: 220px");
  });

  it("displays: the two-column controls key off the card width, not the page (A-052)", () => {
    const css = read("styles/app.css");
    expect(css).toContain("container: display-card / inline-size");
    expect(css).toContain("@container display-card (min-width: 900px)");
  });

  it("setup: only the onboarding page gives up the content padding (A-047)", () => {
    const css = read("styles/app.css");
    expect(block(css, '.app[data-takeover="on"] .content')).not.toContain("padding: 0");
    expect(css).toContain(".content:has(.onboarding-page)");
    const chain = read("views/chain/chain.module.css");
    expect(block(chain, ".root")).toContain("padding: var(--s8)");
    expect(block(chain, ".chainStage")).toContain("overflow-y: auto");
    expect(block(chain, ".footPrimary > :global(.btn):focus-visible")).toContain("outline-offset: 0");
  });

  it("help: a web address wraps at separators, never mid-word (A-049)", () => {
    const address = block(read("styles/app.css"), ".help-key-address");
    expect(address).toContain("overflow-wrap: normal");
    expect(address).toContain("word-break: keep-all");
    expect(address).not.toContain("anywhere");
    expect(address).not.toContain("break-word");
    // The only break opportunities the markup offers are after slashes.
    const help = read("views/HelpView.tsx");
    expect(help).toContain("<wbr />");
    expect(help).toContain('address.split("/")');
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
    expect(pill).toContain("bottom: 44px");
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
    // No height of its own and no second scrollbar: the pane around it takes the column and scrolls (#1161).
    expect(list).not.toContain("max-height");
    expect(list).not.toContain("overflow");
    expect(block(css, ".eff-choose")).toContain("flex: 1 1 auto");
    const pane = block(css, ".eff-choose-grid");
    expect(pane).toContain("flex: 1 1 auto");
    expect(pane).toContain("min-height: 0");
    expect(pane).toContain("overflow: auto");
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
