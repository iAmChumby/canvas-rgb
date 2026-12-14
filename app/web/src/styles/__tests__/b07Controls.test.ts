// B07: shared control styles (issues #715 comment, #725, #728, #738, #741, #746, #749).
//
// jsdom does no layout, so this reads the stylesheet's intent, as the neighbouring
// style tests do: the hand cursor is links-only, a press steps the border, a ghost
// key carries a border and a face, a disabled number and picker dim with their
// label, the hue strip is a full-height target, a stale preview dims, narrow
// device rows keep their words, and the small targets (layer grip, peripheral
// slider track, LED count column) meet their floors.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const read = (p: string) => readFileSync(resolve(process.cwd(), p), "utf8").replace(/\r\n/g, "\n");

type Rule = { selectors: string[]; body: string };

function rules(text: string): Rule[] {
  const out: Rule[] = [];
  let i = 0;
  while (i < text.length) {
    const open = text.indexOf("{", i);
    if (open === -1) break;
    let depth = 1;
    let j = open + 1;
    while (j < text.length && depth > 0) {
      if (text[j] === "{") depth += 1;
      else if (text[j] === "}") depth -= 1;
      j += 1;
    }
    const head = text.slice(i, open).replace(/^[\s\S]*;/, "").replace(/\s+/g, " ").trim();
    const body = text.slice(open + 1, j - 1);
    if (head.startsWith("@")) out.push(...rules(body));
    else out.push({ selectors: head.split(",").map((s) => s.trim()), body });
    i = j;
  }
  return out;
}

const cssRaw = read("src/styles/app.css");
const css = cssRaw.replace(/\/\*[\s\S]*?\*\//g, "");
const app = rules(css);
const tokens = read("src/styles/tokens.css");

function ruleFor(selector: string): Rule | undefined {
  return app.find((rule) => rule.selectors.includes(selector));
}

describe("the hand cursor is for links only (#749)", () => {
  it("puts cursor: pointer on anchor rules and nowhere else in app.css", () => {
    const handRules = app.filter((rule) => /cursor:\s*pointer/.test(rule.body));
    expect(handRules.length).toBeGreaterThan(0);
    for (const rule of handRules) {
      for (const selector of rule.selectors) {
        expect(selector.startsWith("a."), `hand cursor on a non-link: ${selector}`).toBe(true);
      }
    }
  });
});

describe("a press reads in greyscale (#749)", () => {
  it("steps the border on a held button, icon button and chip", () => {
    for (const selector of [
      ".btn:active:not(:disabled):not(.btn-primary)",
      ".ibtn:active:not(:disabled)",
      "button.chip:active:not(:disabled)",
    ]) {
      const rule = ruleFor(selector);
      expect(rule, `no press rule for ${selector}`).toBeDefined();
      expect(rule!.body).toContain("border-color: var(--ink)");
    }
  });
});

describe("a ghost key is a key at rest (#746)", () => {
  it("gives .btn-ghost a face and a drawn edge", () => {
    const ghost = ruleFor(".btn.btn-ghost");
    expect(ghost).toBeDefined();
    expect(ghost!.body).toContain("background: var(--raised)");
    expect(ghost!.body).toContain("border-color: var(--control-line)");
  });
});

describe("a disabled row dims as one row (#738)", () => {
  it("dims the number box and the picker trigger", () => {
    for (const selector of [".num:disabled", ".select-trigger:disabled"]) {
      const rule = ruleFor(selector);
      expect(rule, `no disabled rule for ${selector}`).toBeDefined();
      expect(rule!.body).toContain("color: var(--disabled-ink)");
      expect(rule!.body).toContain("cursor: not-allowed");
    }
  });

  it("keeps a disabled picker trigger's face still on hover", () => {
    // hardware.css lifts .select-trigger:hover with a background-color; the disabled rule must set its own.
    const rule = ruleFor(".select-trigger:disabled");
    expect(rule).toBeDefined();
    expect(rule!.body).toContain("background-color: var(--raised)");
  });

  it("dims the label of a row with a disabled control", () => {
    const rule = ruleFor(".prop-item:has(:disabled) .field-label");
    expect(rule).toBeDefined();
    expect(rule!.body).toContain("color: var(--disabled-ink)");
  });
});

describe("the hue strip is a target, not a line (#725)", () => {
  it("makes the strip at least 24px tall with the paint inside it", () => {
    const hue = ruleFor(".picker-hue");
    expect(hue).toBeDefined();
    const height = Number(/height:\s*(\d+)px/.exec(hue!.body)?.[1] ?? "0");
    expect(height).toBeGreaterThanOrEqual(24);
    expect(hue!.body).toContain("background-clip: content-box");
  });
});

describe("a stale preview does not play live (#741)", () => {
  it("dims the canvas in the error state", () => {
    const dimmed = app.find((rule) =>
      rule.selectors.includes('.eff-live[data-preview="error"] .preview-canvas'),
    );
    expect(dimmed).toBeDefined();
    expect(dimmed!.body).toContain("opacity: 0.45");
  });
});

describe("narrow device rows keep their alignment and words (#715 comment)", () => {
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

  it("left-aligns the name column in the row direction", () => {
    expect(narrowBlock()).toMatch(/\.rd-devices \.rd-dev-who \{[^}]*justify-content: flex-start;/);
  });

  it("keeps the Balance word on the key and hides the glyph instead", () => {
    const block = narrowBlock();
    expect(block).not.toMatch(/\.wb-key-text \{[^}]*display: none;/);
    expect(block).toMatch(/\.wb-key-glyph \{[^}]*display: none;/);
  });
});

describe("the fan mode word is never hidden (#728)", () => {
  it("sets no mode-state to font-size 0 at any width", () => {
    const hidden = app.filter(
      (rule) =>
        rule.selectors.some((s) => s.includes(".mode-state")) && /font-size:\s*0/.test(rule.body),
    );
    expect(hidden).toEqual([]);
  });
});

describe("small targets meet their floors (#725)", () => {
  it("widens the peripherals sections so the slider track can be steered", () => {
    const sections = ruleFor(".rd-peri-sections");
    expect(sections).toBeDefined();
    const columns = Number(/columns:\s*(\d+)px/.exec(sections!.body)?.[1] ?? "0");
    expect(columns).toBeGreaterThanOrEqual(360);
  });

  it("makes the layer grip at least 24px wide and tall", () => {
    const grip = ruleFor(".layer-grip");
    expect(grip).toBeDefined();
    const width = Number(/width:\s*(\d+)px/.exec(grip!.body)?.[1] ?? "0");
    const height = Number(/height:\s*(\d+)px/.exec(grip!.body)?.[1] ?? "0");
    expect(width).toBeGreaterThanOrEqual(24);
    expect(height).toBeGreaterThanOrEqual(24);
  });

  it("gives the LED count column room for the range it names (#715 comment)", () => {
    expect(tokens).toContain("minmax(110px, max-content)");
    expect(tokens).not.toContain("110px 104px");
  });
});
