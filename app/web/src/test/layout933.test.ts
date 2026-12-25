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

  it("scenes: the where line truncates before the device name does (A-216)", () => {
    const where = block(read("views/scenes/scenes.module.css"), ".addWhere");
    expect(where).toContain("min-width: 0");
    expect(where).toContain("text-overflow: ellipsis");
    expect(block(read("views/scenes/addDevices.module.css"), ".rowEnd")).not.toContain("flex: none");
  });
});
