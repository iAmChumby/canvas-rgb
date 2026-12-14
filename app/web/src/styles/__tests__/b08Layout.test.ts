// B08: shared-layout fixes (issues #743, #754, #755).
//
// jsdom does no layout, so this reads the stylesheet's intent, as the neighbouring
// style tests do: the rail's rows reach the window edge, the mid-width rail draws
// its labels, the type scale names the caption and title steps the editor already
// used, one property-row template serves every kind (and stacks on a phone), the
// effects library leaves the screen while editing, the peripheral keys wrap on a
// phone, the phone stack column scrolls when its error card is present, the tray
// library wraps in one vertical scroll, and the narrow device rows keep their gaps
// with the header's Set up key on the row.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");

const css = read("src/styles/app.css").replace(/\/\*[\s\S]*?\*\//g, "");
const tokens = read("src/styles/tokens.css");
const wiring = read("src/views/chain/wiring.module.css").replace(/\/\*[\s\S]*?\*\//g, "");

describe("the rail's rows reach the window edge (#754)", () => {
  it("takes the rail's left padding away and puts it inside each row", () => {
    expect(css).toMatch(/\.rail \{\n[^}]*padding: var\(--s3\) var\(--s3\) var\(--s3\) 0;/);
    expect(css).toMatch(/\.rail-link \{\n[^}]*padding: 0 10px 0 calc\(var\(--s3\) \+ 10px\);/);
  });

  it("drops the row's left radius so the edge-to-edge fill is not clipped", () => {
    expect(css).toMatch(/\.rail-link \{\n[^}]*border-radius: 0 var\(--r-md\) var\(--r-md\) 0;/);
  });
});

describe("the mid-width rail draws its labels (#743)", () => {
  it("no longer clips the rail label to a one-pixel box", () => {
    expect(css).not.toMatch(/^  \.rail-label \{\s*position: absolute;[^}]*clip: rect\(0 0 0 0\);/m);
  });

  it("lays each mid-width row out as icon over name", () => {
    expect(css).toMatch(/\.rail-link \{\n\s*display: grid;/);
    expect(css).toMatch(/\.rail-link \.rail-label \{/);
    expect(css).toMatch(/height: 52px;/);
  });
});

describe("the type scale names every step the editor uses (#755)", () => {
  it("defines the caption and title steps beside their neighbours", () => {
    expect(tokens).toContain("--t12: 12px;");
    expect(tokens).toContain("--t18: 18px;");
  });
});

describe("one property-row template for every kind (#754, #755)", () => {
  it("gives the base row the narrow label column and the shared value column", () => {
    expect(css).toMatch(/\.prop-item \{\n\s*display: grid;\n\s*grid-template-columns: minmax\(64px, 96px\) minmax\(0, 1fr\) 64px;/);
    expect(css).not.toMatch(/\.prop-item \{\n\s*display: grid;\n\s*grid-template-columns: minmax\(120px, 170px\)/);
  });

  it("removes the per-kind templates that split the control column", () => {
    expect(css).not.toMatch(/\.prop-item\[data-kind="number"\] \{\n\s*\/\*[^>]*grid-template-columns:/);
    expect(css).not.toContain("grid-template-columns: minmax(64px, 96px) minmax(0, 1fr) 64px;\n  gap: var(--s3);");
  });

  it("stacks every row's label above its control on a phone", () => {
    expect(css).not.toMatch(/\.prop-item:not\(\[data-kind="number"\]\) \{/);
    expect(css).toMatch(/\n  \.prop-item \{\n\s*grid-template-columns: minmax\(0, 1fr\) 64px;/);
    expect(css).toMatch(/\n  \.prop-item \.field-label \{\n\s*grid-column: 1 \/ -1;/);
  });
});

describe("the effects library leaves the screen while editing (#755)", () => {
  it("hides the gallery column and its filter row in edit mode", () => {
    expect(css).toMatch(/\.rd-eff-body\[data-editing="true"\] \{\n\s*grid-template-columns: minmax\(0, 1fr\);/);
    expect(css).toMatch(/\.rd-eff-body\[data-editing="true"\] \.rd-eff-gallery \{\n\s*display: none;/);
    expect(css).toMatch(/\.rd-effects:has\(\.rd-eff-body\[data-editing="true"\]\) \.effect-toolbar \{\n\s*display: none;/);
  });
});

describe("peripheral keys wrap on a phone (#754)", () => {
  it("wraps the row that actually holds the keys, inside the scrolling strip", () => {
    // PeripheralsView renders the keys inside the LoadFrame, not as children of
    // .rd-peri-keys: wrapping the strip alone changed nothing on screen (review of PR 774).
    expect(css).toMatch(/\.rd-peri-keys \.load-frame\.load-col\[data-state="ready"\] \{\n\s*flex-wrap: wrap;/);
    expect(css).not.toMatch(/\.rd-peri-keys \{\n\s*flex-wrap: wrap;\n\s*overflow-x: visible;/);
  });
});

describe("a focused rail row shows its whole ring (#754)", () => {
  it("draws the rail row's focus ring inset, clear of the window edge it now touches", () => {
    expect(css).toMatch(/\.rail-link:focus-visible \{\n\s*outline-offset: -2px;/);
  });
});

describe("the phone stack column scrolls for its save error (#755)", () => {
  it("scrolls the main column while the error card is present and keeps the card whole", () => {
    expect(css).toMatch(/\.rd-stacks-phone \.rd-stack-main:has\(> \[data-anatomy="error-state"\]\) \{\n\s*overflow-y: auto;/);
    expect(css).toMatch(/\.rd-stacks-phone \.rd-stack-main > \[data-anatomy="error-state"\] \{\n\s*flex: 0 0 auto;/);
  });
});

describe("the tray library wraps in the one vertical scroll (#755)", () => {
  it("lays tray tiles out in a wrapping grid with no sideways scroll", () => {
    expect(css).not.toMatch(/\.rd-library\[data-mode="tray"\] \.rd-library-grid \{\n\s*grid-template-columns: none;/);
    expect(css).toMatch(/\.rd-library\[data-mode="tray"\] \.rd-library-grid \{\n\s*grid-template-columns: repeat\(auto-fill, minmax\(112px, 1fr\)\);/);
  });

  it("leaves the layers list to the column's own scroll at short heights", () => {
    expect(css).toMatch(/\.rd-layers > \.layer-list \{\n\s*max-height: none;\n\s*overflow: visible;/);
  });

  it("lets the tray column itself scroll at every height, so the wrapped grid is reachable", () => {
    // At 768x1024 the page box is tall enough to miss the short-window rule, and the
    // wrapped tray made the column taller than the box: what fell past it was clipped
    // with no scroller able to reach it (bar-check, builder at 768x1024).
    expect(css).toMatch(/\.rd-stack-body\[data-library="tray"\] \.rd-stack-main \{\n\s*overflow-y: auto;/);
    expect(css).toMatch(/\.rd-stack-body\[data-library="tray"\] \.rd-layers > \.layer-list \{\n\s*max-height: none;/);
  });
});

describe("the narrow device rows keep their gaps (#754 note)", () => {
  function narrowBlock(): string {
    // Several 760px container blocks exist; the device rows live in the one that
    // also carries the Balance key.
    let at = css.indexOf("@container page (max-width: 760px)");
    expect(at).toBeGreaterThan(-1);
    while (at !== -1) {
      const end = css.indexOf("\n}", at);
      const block = css.slice(at, end);
      if (block.includes(".wb-key")) return block;
      at = css.indexOf("@container page (max-width: 760px)", at + 1);
    }
    throw new Error("no 760px block with the Balance key");
  }

  it("puts a full gap between the status word, the strip and the count", () => {
    const block = narrowBlock();
    expect(block).toMatch(/column-gap: var\(--s3\);/);
    expect(block).not.toMatch(/\.rd-devices \.rd-dev-row \.state,\n\s*\.rd-devices \.rd-zone \.state \{\n\s*flex: 0 0 100px;/);
  });
});

describe("the header row keeps its Set up key on the row (#754 note)", () => {
  it("puts the key right after the state, before the strip", () => {
    expect(wiring).toMatch(/\.key \{\n\s*order: 3;/);
    expect(wiring).not.toMatch(/\.key \{\n\s*order: 7;/);
  });
});
