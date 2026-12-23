// L2: the leftovers the earlier batch builders fixed only in part (#725, #743, #749, #755, #757).
//
// jsdom does no layout, so this reads the stylesheets' intent, as the neighbouring style
// tests do: the scene sheet's Next key sits at the right edge, effect and pattern names wrap
// to two lines instead of being cut to fragments, the mask chip separates its picture from
// its remove key, and the narrow layer row keeps a short visible verb on its mask key.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");
const strip = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "");

const css = strip(read("src/styles/app.css"));
const motion = strip(read("src/styles/motion.css"));
const scenes = strip(read("src/views/scenes/scenes.module.css"));

/** One rule's declarations, by its selector. */
function rule(sheet: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return sheet.match(new RegExp(`${escaped} \\{[^}]*\\}`))?.[0] ?? "";
}

describe("the scene sheet's Next key sits at the right edge (#749)", () => {
  it("right-aligns the commit key instead of hanging it under the field", () => {
    expect(rule(scenes, ".sheetNext")).toContain("align-self: flex-end;");
    expect(rule(scenes, ".sheetNext")).not.toContain("flex-start");
  });
});

describe("effect and pattern names wrap instead of being cut (#755)", () => {
  it("gives a gallery card's name two lines, then a cut", () => {
    const name = rule(motion, ".effect-card-name");
    expect(name).toContain("-webkit-line-clamp: 2;");
    expect(name).not.toContain("white-space: nowrap;");
    expect(name).not.toContain("text-overflow: ellipsis;");
  });

  it("gives the inspector's description two lines, then a cut", () => {
    const desc = rule(css, ".rd-effects .rd-eff-desc");
    expect(desc).toContain("-webkit-line-clamp: 2;");
    expect(desc).not.toContain("white-space: nowrap;");
    expect(desc).not.toContain("text-overflow: ellipsis;");
  });

  it("lets a device's name in a group wrap rather than ellipsize", () => {
    const member = rule(scenes, ".memberName :global(.one-line)");
    expect(member).toContain("white-space: normal;");
    expect(member).toContain("-webkit-line-clamp: 2;");
    expect(member).not.toContain("text-overflow: ellipsis;");
  });
});

describe("the mask chip separates its picture from its remove key (#757)", () => {
  it("puts a spacing step and a divider between the thumb and the x", () => {
    expect(rule(css, ".rd-mask-chip")).toContain("gap: var(--s2);");
    const x = rule(css, ".rd-mask-chip .rd-mask-chip-x");
    expect(x).toContain("border-left: 1px solid var(--line-2);");
  });
});

describe("the narrow layer row keeps a visible verb on its mask key (#743)", () => {
  it("shortens the text to Mask instead of dropping it", () => {
    expect(css).toMatch(
      /\.rd-layers \.layer-keys > \.btn \.rd-btn-text::after \{\n\s*content: attr\(data-short\);\n\s*font-size: var\(--t14\);/,
    );
    expect(css).not.toMatch(/\.rd-layers \.layer-keys > \.btn \.rd-btn-text \{\n\s*display: none;/);
  });
});

describe("the live preview carries its own stop key (#729)", () => {
  it("pins the pause key on the picture's corner", () => {
    expect(rule(css, ".eff-live-pause")).toContain("position: absolute;");
    expect(rule(css, ".eff-live-frame")).toContain("position: relative;");
  });
});

describe("the preview's Pause key stays opaque when pressed (#729)", () => {
  it("restates the opaque face for the pressed state, after the shared pressed wash", () => {
    const pressed = css.indexOf('.eff-live-pause[aria-pressed="true"]');
    expect(pressed).toBeGreaterThan(-1);
    expect(pressed).toBeGreaterThan(css.indexOf('.ibtn[aria-pressed="true"]'));
    const block = css.slice(pressed, css.indexOf("}", pressed));
    expect(block).toContain("background: var(--raised);");
  });
});
