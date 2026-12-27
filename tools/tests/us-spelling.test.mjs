// What a person reads is spelled the US way ("color", "license"). Prose is read whole; in code
// only the strings are (plus the doc comments clap prints as help). Identifiers, keys, code spans,
// URLs and comments are not prose. The editor's own text has its guard in app/web/src/test.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const root = fileURLToPath(new URL("../../", import.meta.url));
const ts = createRequire(new URL("../../app/web/package.json", import.meta.url))("typescript");

/** One British stem or word per entry; a match may sit inside a longer word ("recoloured"). */
const WORDS = [
  "colou(?!mb)", "favour", "behaviour", "neighbour", "honour", "labour", "humour", "harbour",
  "flavour", "rumour", "armour", "vapour", "endeavour", "centre", "centring", "fibre", "litre",
  "theatre", "calibre", "metres?\\b", "licence", "licenc", "defence", "offence", "pretence",
  "grey", "catalogu", "analogue", "dialogue", "artefact", "judgement", "ageing", "aluminium",
  "storey", "mould", "sceptic", "tyre", "plough\\b", "cosy\\b", "maths\\b", "speciality",
  "programmes?\\b", "orientated", "amongst", "whilst", "towards", "learnt", "spelt\\b",
  "practis", "enrol(s|ment)?\\b", "fulfil(s|ment)?\\b", "instalment", "skilful", "enquir",
  "focuss", "queueing", "per cent\\b", "cancell(ed|ing)", "labell", "modell(ed|ing)",
  "travell(ed|ing|er)", "signall(ed|ing)", "levell(ed|ing)", "diall", "channell", "totall(ed|ing)",
  "(organ|recogn|initial|custom|minim|maxim|optim|synchron|author|serial|normal|priorit|summar" +
    "|real|sanit|util|final|visual|memor|special|emphas|apolog|categor|capital|stabil|virtual" +
    "|central|local|random|token|quant|modern|general|item|equal|personal|synthes|discret" +
    "|linear|raster|vector|parameter|styl|digit|italic)is(e|ed|es|er|ers|ing|ation|ations|able)\\b",
  "(analys|paralys|catalys)(e|ed|ing|er)\\b",
];
const BRITISH = new RegExp(`(?:${WORDS.join("|")})`, "i");

const SKIP = [
  /^app\/web\/src\//, // usSpellingGuard.test.ts
  /^crates\/canvas-proto\//, // the spine
  /^CHANGELOG\.md$/, // released sections
  /^site\/public\//, // generated from sources read here
  /^tools\/tests\//,
  /(^|\/)(tests|fixtures|__tests__)\//,
  /^site\/src\/lib\/stock-effects\.generated\.ts$/, // generated from the stock effects
  /\/examples\/.*_vectors\.rs$/, // their output must match fixtures in app/web/src
  /(^|\/)([a-z_]*_)?tests\.rs$/,
  /\.test\.[cm]?[jt]sx?$/,
];

/** The line breaks of a removed block, so later lines keep their numbers. */
const blank = (block) => block.replace(/[^\n]/g, "");

/** `text` without what is quoted as code: spans, link targets, URLs, anchors. */
const prose = (text) =>
  text
    .replace(/\bArmoury ?Crate\b/gi, " ") // a product's name, also as a file name
    // A code span ends at its own backticks and never runs past a paragraph.
    .replace(/(?<!`)(`+)(?!`)((?:(?!\r?\n[ \t]*\r?\n)[\s\S])*?)(?<!`)\1(?!`)/g, (span) => " " + blank(span))
    .replace(/\]\([^)]*\)/g, "]")
    .replace(/\bhttps?:\/\/\S+/g, " ")
    .replace(/(^|\s)(--?|\.|#)[\w-]+/g, "$1")
    .replace(/\S*(_|::|\/|\\)\S*/g, " ");

const found = (file, line, text) => (BRITISH.test(text) ? [`${file}:${line} ${text.trim().slice(0, 160)}`] : []);

/** Markdown and templates: every line outside a fenced block and an HTML comment. */
function markdown(source, file) {
  const text = source
    .replace(/<!--[\s\S]*?-->/g, blank)
    .replace(/^[ \t]*(```|~~~)[\s\S]*?^[ \t]*\1/gm, blank);
  return prose(text)
    .split("\n")
    .flatMap((line, i) => found(file, i + 1, line));
}

/** A string is read when it has a space in or around it, or opens with a capital. */
const literal = (file, line, text) =>
  /\s/.test(text) || /^[A-Z]/.test(text) ? found(file, line, prose(text)) : [];

/** Rust, PowerShell and Inno Setup: the string literals, found by skipping what is not one. */
function strings(source, file) {
  const rust = file.endsWith(".rs");
  const token = rust
    ? /(\/\/[^\n]*)|(\/\*[\s\S]*?\*\/)|b?r(#*)"([\s\S]*?)"\3|'(?:\\.[^']*|[^\\'\n])'|b?"((?:\\[\s\S]|[^"\\])*)"/g
    : file.endsWith(".iss")
      ? /(^[ \t]*;[^\n]*|\/\/[^\n]*)|(\{[^}\n"']*\})|"([^"\n]*)"|'([^'\n]*)'/gm
      : /(<#[\s\S]*?#>|#[^\n]*)|@(["'])\r?\n([\s\S]*?)\n\2@|"((?:`[\s\S]|""|[^"`])*)"|'((?:''|[^'])*)'/g;
  const help = rust && /derive\([^)]*\b(Parser|Subcommand|Args|ValueEnum)\b/.test(source);
  // A `mod tests` at the end of a file asserts on text; nobody reads it.
  const code = rust ? source.split(/^#\[cfg\(test\)\]\r?\nmod \w+ \{/m)[0] : source;
  const out = [];
  for (const m of code.matchAll(token)) {
    const line = code.slice(0, m.index).split("\n").length;
    if (rust) {
      if (help && m[1]?.startsWith("///")) out.push(...found(file, line, prose(m[1])));
      const text = m[4] ?? m[5];
      if (text !== undefined) out.push(...literal(file, line, text.replace(/\{[^{}\n]*\}/g, "")));
    } else {
      const text = file.endsWith(".iss") ? (m[3] ?? m[4]) : (m[3] ?? m[4] ?? m[5]);
      if (text !== undefined) out.push(...literal(file, line, text.replace(/\$\([^)]*\)|\$[\w:.]+/g, "")));
    }
  }
  return out;
}

/** JavaScript, TypeScript and JSX: strings, template parts and JSX text. */
function script(source, file) {
  const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const out = [];
  const walk = (node) => {
    if (ts.isStringLiteralLike(node) || ts.isTemplateLiteralToken(node) || ts.isJsxText(node)) {
      const line = tree.getLineAndCharacterOfPosition(node.getStart()).line + 1;
      out.push(...literal(file, line, node.text));
    }
    ts.forEachChild(node, walk);
  };
  walk(tree);
  return out;
}

function british(source, file) {
  if (/\.(md|hbs)$|ISSUE_TEMPLATE\/.*\.yml$/.test(file)) return markdown(source, file);
  if (/\.(rs|ps1|iss)$/.test(file)) return strings(source, file);
  if (/\.([cm]?js|tsx?)$/.test(file)) return script(source, file);
  // A stock effect's page: its title and the labels of its controls.
  if (/\.html$/.test(file))
    return source.split("\n").flatMap((line, i) =>
      [...line.matchAll(/<title>([^<]*)<|(?:label|tooltip|content|values)="([^"]*)"/g)].flatMap((m) =>
        literal(file, i + 1, m[1] ?? m[2]),
      ),
    );
  return [];
}

test("what a person reads has US spelling", () => {
  const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard"], {
    cwd: root,
    encoding: "utf8",
  })
    .split("\n")
    .filter((file) => file && !SKIP.some((skip) => skip.test(file)));
  assert.ok(files.length > 300, `only ${files.length} files listed`);
  const hits = files.flatMap((file) => {
    try {
      return british(readFileSync(root + file, "utf8"), file);
    } catch (error) {
      if (error.code === "ENOENT") return []; // deleted, not yet committed
      throw error;
    }
  });
  assert.deepEqual(hits, [], `British spelling:\n${hits.join("\n")}`);
});

test("strings, help and prose are read; keys, code and comments are not", () => {
  const count = (source, file) => british(source, file).length;
  assert.equal(count('println!("No colour set");', "a.rs"), 1);
  assert.equal(count("#[derive(Args)]\n/// The colour to set\nstruct A;", "a.rs"), 1);
  assert.equal(count('// a colour\nlet led_colour = "led-colour"; println!("{colour} set");', "a.rs"), 0);
  assert.equal(count('const a = <p>No colour</p>; const b = "Licence";', "a.tsx"), 2);
  assert.equal(count('const css = { "led-colour": 1, colour: "grey" }; // grey', "a.ts"), 0);
  assert.equal(count('Write-Host "Cancelled by you"  # the colour', "a.ps1"), 1);
  assert.equal(count("The grey one.", "a.md"), 1);
  assert.equal(count("Set `colour` in [the file](docs/colour.md).\n```\ngrey\n```\n--colour", "a.md"), 0);
  assert.equal(count("An optimistic parameter of the program.", "a.md"), 0);
});
