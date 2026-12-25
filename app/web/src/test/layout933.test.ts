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

  it("scenes: the where line truncates before the device name does (A-216)", () => {
    const where = block(read("views/scenes/scenes.module.css"), ".addWhere");
    expect(where).toContain("min-width: 0");
    expect(where).toContain("text-overflow: ellipsis");
    expect(block(read("views/scenes/addDevices.module.css"), ".rowEnd")).not.toContain("flex: none");
  });
});
