// Readable small labels and visible states (#935): the rail value and the "Playing scene"
// caption wore --mute, which falls under 4.5:1 on the tinted active rail row and on a light
// well; the area picker's LED dots had no fill at all (the SVG default black); and a pressed
// plain button (.btn[aria-pressed]) had no pressed look, unlike .ibtn and .chip.
// jsdom does no layout, so this reads the stylesheets' intent, as the neighbouring style
// tests do. The measured ratios are in the pull request.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");
const strip = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "");

const css = strip(read("src/styles/app.css"));
const effects = strip(read("src/views/EffectsView.module.css"));

/** One rule's declarations, by its selector. Several rules can share a selector (for example
 *  `.rail-value` in a container query), so pass a declaration the wanted rule must carry. */
function rule(sheet: string, selector: string, mustContain?: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const all = sheet.match(new RegExp(`${escaped} \\{[^}]*\\}`, "g")) ?? [];
  return all.find((r) => !mustContain || r.includes(mustContain)) ?? "";
}

describe("small grey words read at 4.5:1 or better (#935)", () => {
  it("sets the rail value in the dim ink, which clears 4.5:1 on the active (live-tinted) row in both themes", () => {
    const value = rule(css, ".rail-value", "flex: 1 1 auto");
    expect(value).toContain("color: var(--dim);");
    expect(value).not.toContain("color: var(--mute);");
  });

  it("sets the playing-scene caption in the dim ink, which clears 4.5:1 on its well in both themes", () => {
    const scope = rule(effects, ".appliedScope");
    expect(scope).toContain("color: var(--dim);");
    expect(scope).not.toContain("color: var(--mute);");
  });
});

describe("the area picker's light positions are marked (#935)", () => {
  it("fills the LED dots in the dim ink instead of the SVG default black", () => {
    const dot = rule(css, ".rd-desk .led-dot");
    expect(dot).toContain("fill: var(--dim);");
  });
});

describe("a pressed plain button looks pressed (#935)", () => {
  it("gives .btn[aria-pressed] the chip's pressed face, past the ghost face and off the primary one", () => {
    const pressed = rule(css, '.btn[aria-pressed="true"]:not(.btn-primary)');
    expect(pressed).toContain("background: var(--live-soft);");
    expect(pressed).toContain("border-color: var(--live);");
    expect(pressed).toContain("color: var(--ink);");
    expect(pressed).toContain("box-shadow: 0 0 0 var(--skirt);");
    // After the ghost face, so a pressed ghost key tints too; the primary key keeps its face.
    expect(css.indexOf('.btn[aria-pressed="true"]:not(.btn-primary)')).toBeGreaterThan(css.indexOf(".btn-ghost:disabled"));
  });
});
