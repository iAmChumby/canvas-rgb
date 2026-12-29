// The page bar, the status strip and the rail are measured in a real browser (issue #586).
//
// jsdom has no layout, so a unit test cannot see "Fan…" where "Fans" should be. This serves the
// static export (app/web/out) on loopback and drives it with headless Chromium. With no Tauri host
// the editor uses its demo backend, so no daemon and no dev server are needed. The check walks the
// bar, the strip, the rail, the status popover and the command palette at seven sizes and in both
// colour schemes, and fails when a leaf of text is drawn shorter than its full text, when a fact or
// an action leaves the bar with no home, or when a page that must fit scrolls.
//
// It also carries the `cause:css-layout` class check (#591, #596, #597): over every view it fails
// when content inside the page is clipped with no scroller able to reach it, when two sibling rows
// are drawn over each other, or (at phone width) when the page bar's primary key leaves the
// viewport with the page scrolled to its bottom.
//
// Usage (after `npm --prefix app/web run build`):
//   node tools/bar-check.mjs                  exit 1 on any failure
//   node tools/bar-check.mjs --workers <n>    walk n size and theme pairs at once (default 4; 3 on a PC)
//   node tools/bar-check.mjs --shard <i>/<n>  walk only the i-th of n shares of those pairs (CI)
//   node tools/bar-check.mjs --shots <dir>    also save a screenshot of every measured state
//   node tools/bar-check.mjs --mutate-<name>  plant a regression; the check must fail (fix pass 1)
// Output: .build/bar-check/widths.json.

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { browserTurn, TABS } from "./browser-turn.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const out = path.join(repo, "app", "web", "out");
const reportDir = path.join(repo, ".build", "bar-check");
const args = process.argv.slice(2);
const flag = (name) => {
  const i = args.indexOf(name);
  return i === -1 ? null : args[i + 1];
};
const shotsDir = flag("--shots");
const only = flag("--only");
const onlySizes = flag("--sizes");
/** Contexts walked at once. Four pages fit a CI runner's four cores. */
const WORKERS = Number(flag("--workers") ?? Math.min(4, TABS));
if (!Number.isInteger(WORKERS) || WORKERS < 1) throw new Error("--workers takes a whole number, 1 or more");
const mutation = (args.find((a) => a.startsWith("--mutate-")) ?? "").slice(2);
let CHECK_SIZES;
let CHECK_STATES;

export const SIZES = [
  { w: 1920, h: 1040 }, { w: 1440, h: 900 }, { w: 1280, h: 800 },
  { w: 1024, h: 768 }, { w: 900, h: 600 },
];
export const ROUTES = [
  { name: "scenes", url: "/" }, { name: "effects", url: "/effects/" },
  { name: "devices", url: "/devices/" }, { name: "displays", url: "/displays/" },
  { name: "peripherals", url: "/peripherals/" }, { name: "fans", url: "/fans/" },
  { name: "settings", url: "/settings/" }, { name: "help", url: "/help/" },
  { name: "updates", url: "/updates/" }, { name: "credits", url: "/credits/" },
  { name: "patterns", url: "/patterns/" },
];
export const LONG_NAME = "A very long stack name that somebody typed in the builder by hand";
export const LONG_SCENE = "Late night gaming with the desk and case";
const builder = (state, extra = "") =>
  `/effects/?stack=${encodeURIComponent(state === "long-name" ? LONG_NAME : "Sunset glow")}` +
  `&stack-name=${encodeURIComponent(state === "long-name" ? LONG_NAME : "Sunset glow")}` +
  `&state=complete,stack${extra}`;

export const STATES = [
  ...ROUTES.map((r) => ({ ...r, state: "loaded" })),
  { name: "updates", url: "/updates/", state: "loading" },
  { name: "settings", url: "/settings/", state: "loading" },
  // B6: the builder really loads, then a dirty draft and an open rename field.
  { name: "builder", url: builder("loaded"), state: "loaded" },
  { name: "builder", url: builder("long-name"), state: "long-name" },
  { name: "peripherals", url: "/peripherals/?state=reads-on", state: "pending" },
  // #591: a change staged, then the page scrolled to its bottom (the phone-width checks that
  // read this state are gone with the phone layout, #934; the states still walk the bar).
  { name: "fans", url: "/fans/", state: "sticky" },
  { name: "peripherals", url: "/peripherals/?state=reads-on", state: "sticky" },
  // B6: a draft that differs from what is saved, and a name being typed.
  { name: "builder", url: builder("loaded"), state: "dirty" },
  { name: "builder", url: "/effects/?stack=new&state=complete,stack", state: "renaming" },
  // A picture that arrives between the press and the release: the click must still count.
  { name: "builder", url: "/effects/?stack=new&state=complete,stack,hold:thumbnail:1000", state: "late-picture" },
  { name: "effects", url: "/effects/?state=complete,hold:thumbnail:1000", state: "late-picture" },
  { name: "fans", url: "/fans/", state: "dirty" },
  { name: "scenes", url: "/", state: "renaming" },
  // B11: a scene name of any length is drawn once and over nothing.
  { name: "scenes", url: "/", state: "long-scene" },
  // #593: Scenes with the setup finished, the page a person sees every day.
  { name: "scenes", url: "/?state=complete", state: "complete" },
  // B7: a name cut on a narrow window is whole again on a wide one.
  { name: "builder", url: builder("long-name"), state: "regrow" },
  // B10: every secondary key has one home at every width, the bar or the overflow.
  { name: "effects", url: "/effects/?group=g-case", state: "overflow" },
  { name: "builder", url: builder("loaded", "&group=g-case"), state: "overflow" },
  { name: "peripherals", url: "/peripherals/?state=reads-on", state: "overflow" },
  { name: "command-palette", url: "/fans/", state: "palette" },
  { name: "status-popover", url: "/fans/", state: "popover" },
  // #715: a change to take back, so the Devices bar holds both its keys, at their longest.
  { name: "devices", url: "/devices/?state=complete", state: "undo" },
];
/** The size and theme pairs to walk: all of them, or the i-th of n shares for `--shard i/n`. */
export function walks(sizes, shard = null) {
  const all = sizes.flatMap((size) => ["dark", "light"].map((scheme) => ({ size, scheme })));
  if (shard === null) return all;
  const [, i, n] = (/^([1-9]\d*)\/([1-9]\d*)$/.exec(shard) ?? []).map(Number);
  if (!n || i > n) throw new Error(`--shard takes i/n with 1 <= i <= n, not ${shard}`);
  return all.filter((_, at) => at % n === i - 1);
}
CHECK_SIZES = onlySizes ? SIZES.filter((s) => onlySizes.split(",").includes(`${s.w}x${s.h}`)) : SIZES;
CHECK_STATES = only ? STATES.filter((s) => s.name === only || s.state === only) : STATES;
const MIME = {
  ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8", ".json": "application/json; charset=utf-8",
  ".png": "image/png", ".svg": "image/svg+xml", ".woff2": "font/woff2",
  ".woff": "font/woff", ".ico": "image/x-icon", ".txt": "text/plain; charset=utf-8",
};

function resolvePath(urlPath) {
  const clean = decodeURIComponent(urlPath.split("?")[0]);
  let file = path.join(out, clean);
  if (!fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    const asIndex = path.join(out, clean, "index.html");
    if (fs.existsSync(asIndex)) file = asIndex;
  }
  return file.startsWith(out) && fs.existsSync(file) && fs.statSync(file).isFile() ? file : null;
}
const server = http.createServer((req, res) => {
  const file = resolvePath(req.url ?? "/");
  if (!file) { res.writeHead(404); res.end("not found"); return; }
  res.writeHead(200, { "content-type": MIME[path.extname(file)] ?? "application/octet-stream", "cache-control": "no-store" });
  fs.createReadStream(file).pipe(res);
});

/** What the bar looks like now. Runs inside the page. */
export const MEASURE = () => {
  const BAR_PARTS = "a, button, label, input, select, textarea, h1, h2, h3, [role='combobox'], [role='radio'], [role='switch']";
  const norm = (s) => (s ?? "").replace(/\s+/g, " ").trim();
  const label = (el) => {
    const cls = String(el.getAttribute("class") ?? "").trim().split(/\s+/).filter(Boolean).slice(0, 3).map((c) => `.${c}`).join("");
    return `${el.tagName.toLowerCase()}${cls}`;
  };
  const drawn = (el) => {
    const cs = getComputedStyle(el);
    if (cs.display === "none" || cs.visibility === "hidden" || Number(cs.opacity) === 0) return false;
    const r = el.getBoundingClientRect();
    return r.width > 1 && r.height > 1;
  };
  const ownText = (el) => norm([...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.nodeValue).join(" "));
  /** The rectangle the text itself draws, not the box that happens to hold it (B4). */
  const textRect = (el) => {
    const r = document.createRange();
    r.selectNodeContents(el);
    const rects = [...r.getClientRects()].filter((x) => x.width > 0 && x.height > 0);
    if (!rects.length) return null;
    return {
      left: Math.min(...rects.map((x) => x.left)), right: Math.max(...rects.map((x) => x.right)),
      top: Math.min(...rects.map((x) => x.top)), bottom: Math.max(...rects.map((x) => x.bottom)),
    };
  };
  const clipBox = (el) => {
    for (let a = el.parentElement; a; a = a.parentElement) {
      const cs = getComputedStyle(a);
      if (/(hidden|clip|scroll|auto)/.test(cs.overflowX) || /(hidden|clip|scroll|auto)/.test(cs.overflowY)) return a.getBoundingClientRect();
    }
    return null;
  };
  /** True when the box is within the window and is not cut by a clipping ancestor (B2). */
  const fullyVisible = (el) => {
    if (!drawn(el)) return false;
    const r = el.getBoundingClientRect();
    if (r.left < -0.5 || r.right > document.documentElement.clientWidth + 0.5 || r.top < -0.5 || r.bottom > document.documentElement.clientHeight + 0.5) return false;
    const clip = clipBox(el);
    return !clip || (r.left >= clip.left - 0.5 && r.right <= clip.right + 0.5 && r.top >= clip.top - 0.5 && r.bottom <= clip.bottom + 0.5);
  };
  const clip = [];
  const scopes = [".strip-inner", ".rail", ".strip-details", ".cmdk", "main .select-trigger"];
  const seen = new Set();
  for (const scope of scopes) {
    for (const root of document.querySelectorAll(scope)) {
      for (const el of [root, ...root.querySelectorAll("*")]) {
        if (seen.has(el) || el.closest(".fan-curve") || el.closest(".rail-brand")) continue;
        // Inline descendants of a measured line are covered by that line's own measurement;
        // counting them again reports a line box as a clip.
        if (el.closest(".rd-context") && !el.classList.contains("rd-context")) continue;
        seen.add(el);
        if (!drawn(el)) continue;
        const text = ownText(el);
        if (!text) continue;
        const cs = getComputedStyle(el);
        const tr = textRect(el);
        const cb = clipBox(el);
        // Vertical comparisons on inline text report line-box differences, not lost words; only
        // a horizontal overrun of the nearest clipping box is a truncation here.
        const inlineEl = cs.display.startsWith("inline");
        const reference = inlineEl ? el.getBoundingClientRect().width : (cb?.width ?? el.clientWidth);
        // No tolerance (#586 R9): the audit's Fans case is one pixel of a title drawn "Fan…".
        const cut = !!tr && tr.right - tr.left > reference;
        // Any leaf whose content is wider than its own box is drawn short, whatever its `overflow`
        // or `text-overflow` says (#586 R9): an ellipsis is only one way a word is lost.
        const spills = !inlineEl && el.clientWidth > 0 && el.scrollWidth > el.clientWidth;
        if (!cut && !spills) continue;
        const userTitle = el.hasAttribute("data-bar-user-title") || el.closest("[data-bar-user-title]") !== null;
        clip.push({
          selector: label(el), text,
          full: el.closest("[data-tip]")?.getAttribute("data-tip") || el.getAttribute("aria-label") || norm(el.textContent),
          need: Math.round(tr ? tr.right - tr.left : el.scrollWidth),
          given: Math.round(cb ? cb.right - cb.left : el.clientWidth),
          primary: el.hasAttribute("data-bar-primary") || el.closest("[data-bar-primary]") !== null,
          title: el.matches(".rd-title h1") || userTitle, userTitle,
          inBar: el.closest(".strip-inner") !== null, inRail: el.closest(".rail") !== null,
        });
      }
    }
  }
  const shown = (sel) => { const el = document.querySelector(sel); return el ? drawn(el) : false; };
  const box = (sel) => {
    const el = document.querySelector(sel);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { w: Math.round(r.width), need: el.scrollWidth, given: el.clientWidth, visible: fullyVisible(el) };
  };
  const names = [];
  for (const el of document.querySelectorAll(".strip-inner [aria-label], .rail [aria-label], .audio-picker .select-trigger[aria-label]")) {
    if (!drawn(el)) continue;
    const name = norm(el.getAttribute("aria-label"));
    if (el.matches(".audio-picker .select-trigger[aria-label]")) {
      const chosen = norm(el.querySelector('.select-value [data-on="true"]')?.textContent);
      if (chosen && !name.includes(chosen)) names.push({ selector: label(el), visible: chosen, name });
      continue;
    }
    const visible = ownText(el);
    if (visible.length > name.length + 1) names.push({ selector: label(el), visible, name });
  }
  const primaryEl = document.querySelector(".strip-inner [data-bar-primary]");
  const userEl = document.querySelector("[data-bar-user-title]");
  const fullName = userEl?.getAttribute("aria-label") ?? "";
  /** The width the row could give the user's name: what it has now, and the row's spare room. */
  const nameRoom = () => {
    const row = userEl?.closest(".strip-row");
    const titleBox = userEl?.closest(".rd-title");
    if (!row || !titleBox) return 0;
    const px = (v) => parseFloat(v) || 0;
    const used = (box, items) => {
      const shownItems = items.filter((el) => el.offsetWidth > 0);
      return shownItems.reduce((n, el) => {
        const cs = getComputedStyle(el);
        const left = el.classList.contains("strip-controls") ? 0 : px(cs.marginLeft);
        return n + el.offsetWidth + left + px(cs.marginRight);
      }, px(getComputedStyle(box).columnGap) * Math.max(0, shownItems.length - 1));
    };
    const items = [...row.children]
      .flatMap((el) => (el.classList.contains("strip-slot") ? [...el.children] : [el]));
    return Math.round(userEl.offsetWidth + Math.max(0, row.clientWidth - used(row, items)));
  };
  let fullWidth = 0;
  if (userEl && fullName) {
    const cs = getComputedStyle(userEl);
    const probe = document.createElement("span");
    probe.style.cssText = "position:absolute;left:-9999px;top:0;visibility:hidden;white-space:nowrap";
    probe.style.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    probe.textContent = fullName;
    document.body.appendChild(probe);
    fullWidth = probe.getBoundingClientRect().width;
    probe.remove();
  }
  const userTitle = userEl ? {
    present: true, visible: fullyVisible(userEl), full: fullName, fullWidth: Math.round(fullWidth),
    shown: norm(userEl.textContent), room: nameRoom(),
  } : { present: false, visible: false, full: "", fullWidth: 0, shown: "", room: 0 };
  // The bar's keys, fields, captions and headings are drawn whole, inside the bar's row, and no
  // part of the row is drawn over another. #816: every side counts, and every clipping ancestor up
  // to the row, on the axis it clips. The focused field's ring is part of the field.
  const sidesCut = (el) => {
    let { left, right, top, bottom } = el.getBoundingClientRect();
    const own = getComputedStyle(el);
    if (el === document.activeElement && own.outlineStyle !== "none") {
      const ring = Math.max(0, parseFloat(own.outlineOffset) + parseFloat(own.outlineWidth));
      left -= ring; right += ring; top -= ring; bottom += ring;
    }
    const sides = new Set();
    const within = (box, x, y) => {
      if (x && left < box.left - 0.5) sides.add("left");
      if (x && right > box.right + 0.5) sides.add("right");
      if (y && top < box.top - 0.5) sides.add("top");
      if (y && bottom > box.bottom + 0.5) sides.add("bottom");
    };
    const page = document.documentElement;
    within({ left: 0, top: 0, right: page.clientWidth, bottom: page.clientHeight }, true, true);
    for (let a = el.parentElement; a; a = a.parentElement) {
      const bar = a.matches(".strip-inner");
      const cs = getComputedStyle(a);
      within(a.getBoundingClientRect(), bar || cs.overflowX !== "visible", bar || cs.overflowY !== "visible");
      if (bar) break;
    }
    return [...sides];
  };
  const cutControls = [...document.querySelectorAll(`.strip-inner :is(${BAR_PARTS})`)]
    .filter(drawn)
    .map((el) => ({ el, sides: sidesCut(el) }))
    .filter(({ sides }) => sides.length > 0)
    .map(({ el, sides }) => `"${el.getAttribute("aria-label") || norm(el.textContent) || label(el)}" ${el.tagName.toLowerCase()} is cut off on the ${sides.join(", ")}`);
  // #816: a caption in the bar sits beside its field. The bar's row is one line high, so a caption
  // stacked above its field pushes both against the row's edges and drags the title off its line.
  // Nothing clips and nothing leaves the row, so no other rule here sees it.
  const stackedCaptions = [...document.querySelectorAll(".strip-inner label[for]")]
    .filter(drawn)
    .filter((el) => {
      const field = document.getElementById(el.getAttribute("for"));
      return !!field && drawn(field) && el.getBoundingClientRect().bottom <= field.getBoundingClientRect().top + 1;
    })
    .map((el) => norm(el.textContent));
  const parts = [...document.querySelectorAll(".strip-brand, .rd-title, .strip-now, .strip-mark, .rd-actions, .strip-controls")]
    .filter(drawn);
  /** Where a part is painted: its box, and any text that spills out of it unclipped. */
  const painted = (part) => {
    const box = part.getBoundingClientRect();
    const out = { left: box.left, right: box.right, top: box.top, bottom: box.bottom };
    for (const el of [part, ...part.querySelectorAll("*")]) {
      // A tooltip or popover is meant to cover the row; it is not one of the row's parts.
      if (!drawn(el) || !ownText(el) || el.closest('[role="tooltip"], [role="dialog"], [role="menu"]')) continue;
      let hidden = false;
      for (let a = el; a && a !== part; a = a.parentElement) {
        if (Number(getComputedStyle(a).opacity) === 0) hidden = true;
      }
      const tr = hidden ? null : textRect(el);
      if (!tr) continue;
      let { left, right } = tr;
      for (let a = el; a && a !== part.parentElement; a = a.parentElement) {
        if (getComputedStyle(a).overflowX === "visible") continue;
        const r = a.getBoundingClientRect();
        left = Math.max(left, r.left);
        right = Math.min(right, r.right);
      }
      out.left = Math.min(out.left, left);
      out.right = Math.max(out.right, right);
    }
    return out;
  };
  const overlaps = [];
  parts.forEach((a, i) => parts.slice(i + 1).forEach((b) => {
    const p = painted(a);
    const q = painted(b);
    if (Math.min(p.right, q.right) - Math.max(p.left, q.left) > 1 && Math.min(p.bottom, q.bottom) - Math.max(p.top, q.top) > 1) {
      overlaps.push(`${label(a)} over ${label(b)}`);
    }
  }));
  const words = (el) => norm(`${el.getAttribute("aria-label") ?? ""} ${el.innerText ?? ""}`);
  const barActions = [...document.querySelectorAll(".strip-inner .rd-actions button, .strip-inner .rd-actions a, .strip-inner .rd-title a")]
    .filter(fullyVisible).map(words);
  // In the menu the words themselves must be drawn: an icon with a hidden label is not a home.
  const menuActions = [...document.querySelectorAll('[role="dialog"][aria-label="More page actions"] button, [role="dialog"][aria-label="More page actions"] a')]
    .filter(drawn).map((el) => norm(el.innerText));
  const renameFields = [...document.querySelectorAll('input[aria-label="Scene name"]')].filter(drawn);
  const scroller = document.scrollingElement ?? document.documentElement;
  // The `cause:css-layout` class check (#591, #596, #597), over whatever view is open:
  //  (1) content inside the page that a clipping ancestor cuts off, with no scroller between it
  //      and the clip to bring it back (Credits had no pane of its own);
  //  (2) two sibling rows whose boxes are drawn over each other (Devices in a wide, short window);
  //  (3) is the bar's primary key still in the viewport at phone width? The caller scrolls to the
  //      bottom first; `scrollY` says the page really moved, and `primary` says the key is visible.
  const classIssues = [];
  const view = document.querySelector("main.content");
  const carries = (el) =>
    norm(el.innerText ?? "").length > 0 ||
    ["IMG", "SVG", "CANVAS", "INPUT", "BUTTON", "SELECT", "TEXTAREA"].includes(el.tagName);
  const scrolls = (el, axis) => {
    const cs = getComputedStyle(el);
    return /(auto|scroll)/.test(axis === "x" ? cs.overflowX : cs.overflowY);
  };
  if (view) {
    // (1) The page box is the area the shell gives the route. Something that carries content and
    // reaches past it must be reachable by a scroller inside it, or it is lost: that is what
    // Credits was before it had a pane of its own (#596). Nested panes that clip on purpose (the
    // builder's property lists) are not the page's business; only what leaves the page box is.
    const pageBox = view.getBoundingClientRect();
    // Only an axis the page box itself clips can lose content: on a phone it scrolls instead. The
    // vertical axis is the one this class is about (a page cut off below); sideways overflow has
    // its own check above (`docOverflow`), and an edge-to-edge row bleeding into the gutter is a
    // deliberate layout, not lost content.
    const cs0 = getComputedStyle(view);
    const pageClipsY = /(hidden|clip)/.test(cs0.overflowY);
    for (const el of view.querySelectorAll("*")) {
      if (!drawn(el) || !carries(el) || getComputedStyle(el).position === "fixed") continue;
      const r = el.getBoundingClientRect();
      const over = [];
      if (pageClipsY && r.bottom > pageBox.bottom + 1) over.push(["bottom", Math.round(r.bottom - pageBox.bottom)]);
      if (pageClipsY && r.top < pageBox.top - 1) over.push(["top", Math.round(pageBox.top - r.top)]);
      const lost = over.filter(([edge]) => {
        const axis = edge === "left" || edge === "right" ? "x" : "y";
        for (let a = el.parentElement; a && a !== view; a = a.parentElement) if (scrolls(a, axis)) return false;
        return true;
      });
      if (lost.length) {
        classIssues.push(
          `clipped: ${label(el)} "${norm(el.innerText).slice(0, 40)}" is past the page box on the ${lost.map(([e, n]) => `${e} by ${n}px`).join(", ")} with no scroller to reach it`,
        );
      }
    }
    // (2) Sibling rows drawn over each other. A row whose content spills out of a fixed-height
    // box (the short-window device rows before #597) paints its text over the next row even
    // though the two boxes only touch, so a spilling row is compared by its ink, not its box.
    const inkOf = (el) => {
      const box = el.getBoundingClientRect();
      const ink = { left: box.left, right: box.right, top: box.top, bottom: box.bottom };
      // The ink is the words themselves, trimmed: a trailing space is not painted over a key.
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        const raw = n.nodeValue ?? "";
        const start = raw.search(/\S/);
        if (start === -1) continue;
        const end = raw.length - /(\s*)$/.exec(raw)[0].length;
        const owner = n.parentElement;
        if (!owner || owner.closest('[role="tooltip"], [role="menu"], [role="dialog"]')) continue;
        // A control's own words are laid out by the control (and the overflow check owns them);
        // this check is about the page's rows.
        if (owner.closest("button, a, input, select, textarea, [role=\"button\"], [role=\"combobox\"], [role=\"radio\"], [role=\"switch\"]")) continue;
        // A tooltip or popover is meant to cover a row; it is not the row's ink.
        if ([owner, ...ancestorsTo(owner, el)].some((a) => ["fixed", "absolute"].includes(getComputedStyle(a).position))) continue;
        const range = document.createRange();
        range.setStart(n, start);
        range.setEnd(n, end);
        for (const tr of range.getClientRects()) {
          if (!(tr.width > 0 && tr.height > 0)) continue;
          let { left, right, top, bottom } = tr;
          // Words a clipping ancestor keeps in are not painted outside it.
          for (let a = owner; a && a !== el.parentElement; a = a.parentElement) {
            const acs = getComputedStyle(a);
            if (acs.overflowX === "visible" && acs.overflowY === "visible") continue;
            const r = a.getBoundingClientRect();
            if (acs.overflowX !== "visible") { left = Math.max(left, r.left); right = Math.min(right, r.right); }
            if (acs.overflowY !== "visible") { top = Math.max(top, r.top); bottom = Math.min(bottom, r.bottom); }
          }
          if (right <= left || bottom <= top) continue;
          ink.left = Math.min(ink.left, left); ink.right = Math.max(ink.right, right);
          ink.top = Math.min(ink.top, top); ink.bottom = Math.max(ink.bottom, bottom);
        }
      }
      return ink;
    };
    const ancestorsTo = (from, stop) => {
      const list = [];
      for (let a = from; a && a !== stop; a = a.parentElement) list.push(a);
      return list;
    };
    for (const parent of view.querySelectorAll("*")) {
      const rows = [...parent.children].filter((el) => {
        if (!drawn(el) || !carries(el)) return false;
        const cs = getComputedStyle(el);
        return cs.position !== "absolute" && cs.position !== "fixed" && el.getBoundingClientRect().height > 1;
      });
      const boxes = rows.map((el) => el.getBoundingClientRect());
      const hit = (a, b) => {
        const ox = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const oy = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        return ox > 1 && oy > 1 ? `${Math.round(ox)}x${Math.round(oy)}px` : null;
      };
      for (let i = 0; i < rows.length; i++) {
        for (let j = i + 1; j < rows.length; j++) {
          const shared = hit(boxes[i], boxes[j]);
          if (shared) classIssues.push(`overlap: ${label(rows[i])} and ${label(rows[j])} share ${shared}`);
        }
      }
      rows.forEach((el, i) => {
        // Only a row whose content spills below its own box can paint over the row under it: a
        // height that did not grow with wrapped words (#597). Sideways spill is a different
        // matter (a nowrap line under a key), and is not what this class is about.
        if (el.scrollHeight <= el.clientHeight + 1) return;
        const ink = inkOf(el);
        const spilled = { left: boxes[i].left, right: boxes[i].right, top: ink.top, bottom: ink.bottom };
        rows.forEach((other, j) => {
          if (j <= i) return;
          const shared = hit(spilled, boxes[j]);
          if (shared) classIssues.push(`overlap: ${label(el)} paints ${shared} over ${label(other)}`);
        });
      });
    }
  }
  // B12: how far Pause and search stand from the title's own line.
  const middle = (sel) => {
    const el = document.querySelector(sel);
    if (!el || !drawn(el)) return null;
    const r = el.getBoundingClientRect();
    return (r.top + r.bottom) / 2;
  };
  const controlsMid = middle(".strip-controls");
  const titleMid = middle(".rd-title h1");
  // B11: the places that say what is playing. The scene keys are controls, not copies.
  const playing = document.querySelector(".strip-swatch")?.getAttribute("aria-label") ?? "";
  const nameCopies = [...document.querySelectorAll(".strip-effect-name, .rd-scenes-context b, .status-body-line, .rail-value")]
    .filter((el) => drawn(el) && norm(el.textContent).includes(playing)).map(label);
  // The width each part of the row takes, for the thresholds the stylesheet keys on (#586 item 3).
  // A part a container rule has already hidden reports null; the widest sizes give full measures.
  const partWidth = (sel) => {
    const el = document.querySelector(`.strip-inner ${sel}`);
    return el && drawn(el) ? Math.round(el.getBoundingClientRect().width) : null;
  };
  const needs = {
    brand: partWidth(".strip-brand"), title: partWidth(".rd-title"), context: partWidth(".rd-context"),
    now: partWidth(".strip-now"), nowName: partWidth(".strip-effect-name"), nowDetail: partWidth(".strip-now-detail"),
    mark: partWidth(".strip-mark"), markText: partWidth(".strip-mark-text"),
    actions: partWidth(".rd-actions"), secondary: partWidth(".rd-secondary"), primary: partWidth("[data-bar-primary]"),
    controls: partWidth(".strip-controls"), powerWords: partWidth(".strip-power-text"),
    gap: Math.round(parseFloat(getComputedStyle(document.querySelector(".strip-row")).columnGap) || 0),
  };
  return {
    vw: document.documentElement.clientWidth, vh: document.documentElement.clientHeight,
    scrollY: Math.round(scroller.scrollTop),
    docOverflow: scroller.scrollWidth - scroller.clientWidth,
    docHidden: scroller.scrollHeight - scroller.clientHeight,
    controlsOff: controlsMid === null || titleMid === null ? null : Math.round(Math.abs(controlsMid - titleMid)),
    playing, nameCopies,
    names, primary: box("[data-bar-primary]"), primaryPresent: !!primaryEl && fullyVisible(primaryEl),
    userTitle, hasTitleSlot: document.querySelector(".rd-title") !== null,
    isBuilder: document.querySelector("[data-testid='stack-builder']") !== null,
    canvasH: document.querySelector("[data-testid='stack-builder'] .rd-canvas")?.getBoundingClientRect().height ?? null,
    fixtureError: /The stack could not be read/.test(document.body.textContent ?? ""),
    barActions, menuActions, cutControls, overlaps, stackedCaptions,
    pendingWords: [...document.querySelectorAll(".strip-inner .rd-peri-pending-text")].some(fullyVisible),
    statusLost: !!document.querySelector(".strip-mark-text") && !shown(".strip-mark-text") && !shown(".status-body-line"),
    dirty: primaryEl?.getAttribute("data-dirty") === "true",
    naming: shown('[role="dialog"][aria-label="Name the stack"]'),
    renameFields: renameFields.length, renameFocused: renameFields.includes(document.activeElement),
    fanFixed: [...document.querySelectorAll("main [role='radio']")].some((el) => norm(el.textContent) === "Fixed %" && el.getAttribute("aria-checked") === "true"),
    stripW: box(".strip-inner")?.w ?? null,
    barContext: document.documentElement.dataset.barContext ?? null,
    title: box(".rd-title h1"), rail: box(".rail-value"),
    context: box(".rd-context"),
    forms: {
      context: shown(".rd-context"), nowName: shown(".strip-effect-name"),
      nowDetail: shown(".strip-now-detail"), markWords: shown(".strip-mark-text"),
      segmented: shown(".rd-actions [role='radiogroup']"), powerWords: shown(".strip-power-text"),
      stripNow: shown(".strip-now"), railValue: shown(".rail-value"),
      primaryOnPhone: shown("[data-bar-primary]"),
    },
    clip,
    classIssues,
    needs,
  };
};

export const USER_TITLE_FLOOR = 12;
/**
 * What each part of the row needs, with every step of the priority order undone (#586 item 3).
 * The container rules hide the detail, the status words and the power words before this runs, so
 * a probe that read the drawn row would always measure zero for them. Here every part is put back
 * and allowed its natural width, which is the number each threshold is derived from. Nothing is
 * judged from this: it is the arithmetic, recorded beside the measurement.
 */
export const PROBE = () => {
  const strip = document.querySelector(".strip");
  const row = document.querySelector(".strip-row");
  if (!strip || !row) return null;
  const style = document.createElement("style");
  style.textContent = `
    .strip[data-probe] .strip-now { display: inline-flex !important; }
    .strip[data-probe] .strip-now-text { display: inline-flex !important; }
    .strip[data-probe] .strip-now-detail { display: inline !important; }
    .strip[data-probe] .strip-mark-text { display: inline !important; }
    .strip[data-probe] .strip-power-text { display: inline !important; }
    .strip[data-probe] .rd-actions .rd-secondary { display: inline-flex !important; }
    .strip[data-probe] .rd-actions .rd-overflow { display: none !important; }
    .strip[data-probe] .rd-actions [data-bar-primary] .rd-btn-text { font-size: var(--t14) !important; }
    .strip[data-probe] .rd-actions [data-bar-primary] .rd-btn-text::after { content: none !important; }`;
  document.head.appendChild(style);
  strip.dataset.probe = "";
  strip.dataset.measure = "";
  const width = (sel) => {
    const el = document.querySelector(`.strip-inner ${sel}`);
    return el ? Math.round(el.getBoundingClientRect().width) : 0;
  };
  const out = {
    brand: width(".strip-brand"), title: width(".rd-title"), context: width(".rd-context"),
    now: width(".strip-now"), nowDetail: width(".strip-now-detail"),
    mark: width(".strip-mark"), markText: width(".strip-mark-text"),
    actions: width(".rd-actions"), secondary: width(".rd-secondary"), primary: width("[data-bar-primary]"),
    controls: width(".strip-controls"), powerWords: width(".strip-power-text"),
    gap: Math.round(parseFloat(getComputedStyle(row).columnGap) || 0),
  };
  delete strip.dataset.measure;
  delete strip.dataset.probe;
  style.remove();
  return out;
};/** At 960 px and up a page must fit; below that only these pages fit on main (B14). */
const ALWAYS_FIT = new Set(["scenes", "displays"]);
/** The secondary keys each page's overflow state must find a home for. */
const OVERFLOW_ACTIONS = { effects: ["Import", "Back to"], builder: ["Revert", "Back to"], peripherals: ["Revert"] };
const REGROW = { narrow: { width: 900, height: 600 }, wide: { width: 1920, height: 1040 } };

/** How far the title's middle may sit from the keys' middle on one row: baseline alignment of two type sizes. */
const TITLE_LINE_SLACK = 4;
export function judge(m, state) {
  const bad = [];
  const where = `${state.name} ${state.state}`;
  if (!m) return [`${where}: no measurement`];
  // B1: both directions of page scroll are real measurements now.
  if (m.docOverflow > 0) bad.push(`${where}: page scrolls sideways by ${m.docOverflow}px`);
  const mustFit = m.vw >= 960 || ALWAYS_FIT.has(state.name);
  if (mustFit && m.docHidden > 0) bad.push(`${where}: page scrolls down by ${m.docHidden}px`);
  for (const c of m.clip) {
    if (c.userTitle) {
      const shown = c.text.replace(/…/g, "");
      const shownChars = Array.from(shown).length; // code points, as the component floors them
      if (shownChars < USER_TITLE_FLOOR) bad.push(`${where}: user title dropped to ${shownChars} chars, floor ${USER_TITLE_FLOOR}`);
      if (!c.full || Array.from(shown).some((ch) => !c.full.includes(ch))) bad.push(`${where}: user title has no full name in its title or accessible name`);
      continue;
    }
    const kind = c.title ? "title" : c.primary ? "primary action" : c.inRail ? "rail value" : "text";
    bad.push(`${where}: ${kind} ${c.selector} "${c.text}" needs ${c.need}px, given ${c.given}px`);
  }
  for (const n of m.names ?? []) bad.push(`${where}: ${n.selector} accessible name "${n.name}" is shorter than its visible words "${n.visible}"`);
  // B10: one home per action, at every width: whole in the bar, or in the overflow. Never both.
  if (state.state === "overflow") {
    for (const action of OVERFLOW_ACTIONS[state.name]) {
      const inBar = (m.barActions ?? []).some((a) => a.includes(action));
      const inMenu = (m.menuActions ?? []).some((a) => a.includes(action));
      if (!inBar && !inMenu) bad.push(`${where}: ${action} is not reachable from the bar or the overflow menu`);
      if (inBar && inMenu) bad.push(`${where}: ${action} is in the bar and in the overflow menu`);
    }
  }
  for (const c of m.cutControls ?? []) bad.push(`${where}: in the bar, the ${c}`);
  for (const o of m.overlaps ?? []) bad.push(`${where}: ${o}`);
  for (const c of m.stackedCaptions ?? []) bad.push(`${where}: the "${c}" caption is stacked above its field in the bar`);
  if ((m.titleMoved ?? 0) > 1) bad.push(`${where}: the title moved ${m.titleMoved}px when the rename opened`);
  // #816: the title stays on the line of the keys, whatever the row holds beside it.
  if ((m.controlsOff ?? 0) > TITLE_LINE_SLACK) bad.push(`${where}: the title left the bar's line by ${m.controlsOff}px`);
  // The `cause:css-layout` class check (#591, #596, #597): clipped with no way to reach it, or
  // two rows drawn over each other.
  for (const c of m.classIssues ?? []) bad.push(`${where}: ${c}`);
  // B8: status words that left the strip are under it.
  if (m.statusLost && state.state !== "loading") bad.push(`${where}: the status words left the strip and have no home in the page`);
  // B6: each driven state is really on screen.
  if (state.name === "builder" && state.state === "dirty" && !m.dirty) bad.push(`${where}: the builder's Save does not say the draft is unsaved`);
  if (state.name === "builder" && state.state === "renaming" && !m.naming) bad.push(`${where}: the name dialog is not open`);
  if (state.name === "fans" && state.state === "dirty" && !m.fanFixed) bad.push(`${where}: the header's mode did not change`);
  if (state.name === "scenes" && state.state === "renaming") {
    if (m.renameFields !== 1) bad.push(`${where}: ${m.renameFields ?? 0} rename fields are drawn, expected one`);
    else if (!m.renameFocused) bad.push(`${where}: the rename field on screen does not have the focus`);
  }
  if (state.state === "regrow" && m.userTitle.shown !== m.userTitle.full) {
    bad.push(`${where}: user title did not grow back on a wide window: "${m.userTitle.shown}"`);
  }
  // B6: a fixture that cannot load is a failure, never a quiet error-panel capture.
  // The builder's preview was 0 px high on a tall, narrow desktop window.
  if (m.canvasH !== null && m.canvasH < 100) bad.push(`${where}: the builder's preview is ${Math.round(m.canvasH)}px high`);
  if ((m.keysMoved ?? 0) > 1) bad.push(`${where}: Undo, Redo or Save moved ${m.keysMoved}px on the first edit`);
  if (state.name === "builder" && m.fixtureError) bad.push(`${where}: the builder fixture did not load (error panel)`);
  // B2: a required primary must be drawn inside the window, not merely present in the DOM.
  if ((["fans", "effects", "builder"].includes(state.name) || state.state === "pending") && !m.primaryPresent) bad.push(`${where}: the primary action is not visible in the bar`);
  if (state.state === "long-name" && (!m.userTitle.present || !m.userTitle.visible)) bad.push(`${where}: the user-named title is not visible in the bar`);
  if (state.state === "long-name" && !m.userTitle.full) bad.push(`${where}: the user-named title has no full name in its title or accessible name`);
  // B5: a title may only shorten when the full name cannot fit the room that is there.
  if (state.state === "long-name" && m.userTitle.shown) {
    const dots = m.userTitle.shown.includes("…");
    if (dots && m.userTitle.room > 0 && m.userTitle.fullWidth <= m.userTitle.room + 2) {
      bad.push(`${where}: user title is shortened although its ${m.userTitle.fullWidth}px full name fits the ${m.userTitle.room}px room`);
    }
    if (dots && Array.from(m.userTitle.shown.replace(/…/g, "")).length < USER_TITLE_FLOOR) {
      bad.push(`${where}: user title is below its ${USER_TITLE_FLOOR}-character floor`);
    }
  }
  // B11: at the narrowest window, where the rail is collapsed, the playing name is on screen exactly once.
  if (m.vw <= 900 && state.state !== "loading" && m.nameCopies && m.nameCopies.length !== 1) {
    bad.push(`${where}: the playing name "${m.playing}" is on screen ${m.nameCopies.length} times (${m.nameCopies.join(", ") || "nowhere"})`);
  }
  if (state.state === "long-scene" && m.playing !== LONG_SCENE) bad.push(`${where}: the long scene name is not the one playing`);
  return bad;
}

const MUTATIONS = {
  "mutate-title": { css: ".rd-title h1 { max-width: 18px !important; overflow: hidden !important; text-overflow: ellipsis !important; }" },
  "mutate-scroll": { css: "body::after { content: ''; position: absolute; left: 0; top: 0; width: 120vw; height: 1px; }" },
  "mutate-vscroll": { css: ".content { padding-bottom: 1200px !important; }" },
  "mutate-primary": { css: "[data-bar-primary] { display: none !important; }" },
  "mutate-inline": { css: ".strip-effect-name { display: inline-block !important; max-width: 8px !important; overflow: hidden !important; white-space: nowrap !important; text-overflow: ellipsis !important; }" },
  "mutate-overflow": { css: ".rd-actions .rd-secondary, .rd-actions .rd-overflow { display: none !important; }" },
  // A stack that is not there: the builder draws its error panel.
  "mutate-fixture": { url: (u) => u.replace(/\?stack=(?!new)[^&]*/, "?stack=Nope").replace(/&stack-name=[^&]*/, "") },
};

/** Plant a regression in a measurement the DOM cannot reliably hold against React re-renders. */
function plant(m) {
  if (mutation !== "mutate-floor") return m;
  return { ...m, userTitle: { present: true, visible: true, full: "A".repeat(40), fullWidth: 600, shown: "AAAAA…BBBBB", room: 200 } };
}

async function addLayer(page) {
  const tile = page.locator(".rd-library-tile:not([disabled]):visible").first();
  // On a phone the library is behind its own tab under the stage.
  const tab = page.getByRole("radio", { name: "Library" }).or(page.getByRole("tab", { name: "Library" })).first();
  await tile.or(tab).first().waitFor({ timeout: 5000 });
  if ((await tile.count()) === 0) await tab.click({ timeout: 5000 });
  await tile.click({ timeout: 5000 });
}

/**
 * Presses a tile whose picture is still on its way and lets go once it has arrived. The tile is one
 * whose picture has not been asked for yet ("waiting"), so a full hold passes before it can arrive.
 */
async function clickAcrossPicture(page, tiles) {
  const picture = await page.waitForSelector(`${tiles} .thumb[aria-label$=", waiting"]`, { timeout: 5000 });
  await picture.scrollIntoViewIfNeeded();
  await picture.evaluate((el) => {
    addEventListener("pointerdown", () => (el.dataset.pressed = el.dataset.loaded), { capture: true, once: true });
  });
  const box = await picture.boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  if ((await picture.getAttribute("data-pressed")) !== "false") throw new Error("the picture arrived before the press");
  await page.waitForFunction((el) => el.dataset.loaded === "true", picture, { timeout: 10000 });
  await page.mouse.up();
  return picture;
}

/** Where the page's title sits in the bar, to see that opening a rename leaves it there (#816). */
const titleAt = (page) => page.evaluate(() => {
  const title = document.querySelector(".rd-title h1")?.getBoundingClientRect();
  const strip = document.querySelector(".strip")?.getBoundingClientRect();
  return title && strip ? { x: title.left - strip.left, y: title.top - strip.top } : null;
});

/** Where Undo, Redo and Save start, to see that the first edit leaves them there (#797). */
const keysAt = (page) => page.evaluate(() =>
  ["Undo", "Redo", "Save"].map((word) =>
    [...document.querySelectorAll(".strip-inner .rd-actions button")]
      .find((b) => b.offsetWidth > 0 && (b.getAttribute("aria-label") ?? "").startsWith(word))?.getBoundingClientRect().left ?? null));

/** Keeps the last presses and scrolls of the page, for the report on a state that could not be driven. */
const RECORD_PRESSES = () => {
  const log = (window.__presses = []);
  for (const type of ["pointerdown", "pointerup", "click", "scroll"]) {
    addEventListener(type, (event) => {
      const el = event.target instanceof Element ? event.target : null;
      const at = Math.round(performance.now());
      if (type === "scroll" && log.at(-1)?.startsWith("scroll")) log.pop();
      log.push(type === "scroll" ? `scroll @${at}` : `${type} ${(el?.closest("button") ?? el)?.getAttribute("aria-label") ?? el?.tagName} @${at}`);
      if (log.length > 12) log.shift();
    }, true);
  }
};

/** What the page held when a state could not be driven: a rare miss in CI explains itself. */
const PAGE_AT_MISS = () => ({
  now: Math.round(performance.now()),
  presses: window.__presses ?? [],
  undoKeys: [...document.querySelectorAll('button[aria-label^="Undo"]')].map((b) => b.getAttribute("aria-label")),
  open: [...document.querySelectorAll('button[aria-expanded="true"]')].map((b) => b.getAttribute("aria-label") ?? b.textContent.trim()),
  says: [...document.querySelectorAll('[role="status"], [role="alert"]')].map((e) => e.textContent.trim().slice(0, 80)).filter(Boolean),
});

/** Back to the top: the bar is measured where it starts. */
const scrollHome = (page) => page.evaluate(() => {
  for (const el of [document.scrollingElement, document.querySelector(".content")]) el?.scrollTo(0, 0);
});

/** To the bottom of the page, where a phone's bar used to scroll away (#591). */
const scrollBottom = (page) => page.evaluate(() => {
  const el = document.scrollingElement ?? document.documentElement;
  el.scrollTo(0, el.scrollHeight);
});

/**
 * Waits until an element has stood still for a quarter of a second. A panel that opens scrolls the
 * page to show itself, and on a slow runner that scroll moved a key between the press and the
 * release: the click then belongs to neither place. Playwright's own wait covers two frames only.
 */
const standsStill = (locator) => locator.evaluate((el) => new Promise((resolve, reject) => {
  const giveUp = performance.now() + 5000;
  let last = "";
  let since = performance.now();
  const look = () => {
    const now = performance.now();
    const { x, y } = el.getBoundingClientRect();
    if (`${x},${y}` !== last) [last, since] = [`${x},${y}`, now];
    if (now - since >= 250) resolve();
    else if (now > giveUp) reject(new Error("the element never stood still"));
    else requestAnimationFrame(look);
  };
  look();
}), undefined, { timeout: 5000 });

/** Rename in the scene's menu. The bar can still move just after the page loads. */
async function openSceneRename(page) {
  const more = page.getByRole("button", { name: "More about this scene" });
  await standsStill(more);
  await more.click({ timeout: 5000 });
  await page.getByRole("dialog", { name: "More about this scene" }).getByRole("button", { name: "Rename", exact: true }).click({ timeout: 5000 });
}

/** One change that is not on the device yet: writes are allowed, then one setting is picked. */
async function stageChange(page) {
  await page.getByRole("switch", { name: "Change settings on this peripheral" }).click({ timeout: 5000 });
  await page.getByRole("radiogroup", { name: "Polling rate (Hz)" }).getByRole("radio", { name: "500", exact: true }).click({ timeout: 5000 });
  await scrollHome(page);
}

export async function driveState(page, state) {
  if (mutation === "mutate-state") {
    await page.getByRole("button", { name: "No such control" }).click({ timeout: 500 });
  }
  if (state.name === "devices" && state.state === "undo") {
    await page.getByRole("button", { name: "Details for Front fan", exact: true }).click({ timeout: 5000 });
    const step = page.getByRole("button", { name: "Move the start on one LED" });
    await standsStill(step);
    await step.click({ timeout: 5000 });
    // From 1180 px the keys are in the bar; narrower, above the list.
    const home = page.viewportSize().width >= 1180 ? ".strip-inner" : ".rd-devices";
    await page.locator(`${home} button[aria-label^="Undo LED 1"]`).waitFor({ timeout: 5000 });
    await scrollHome(page);
  } else if (state.name === "builder" && state.state === "dirty") {
    await addLayer(page);
    await page.waitForSelector("[data-bar-primary][data-dirty='true']", { timeout: 5000 });
  } else if (state.name === "builder" && state.state === "late-picture") {
    await clickAcrossPicture(page, ".rd-library-tile:not([disabled])");
    await page.waitForSelector("[data-bar-primary][data-dirty='true']", { timeout: 5000 });
  } else if (state.name === "effects" && state.state === "late-picture") {
    // A stack's card opens its builder instead, so it is left out.
    const picture = await clickAcrossPicture(page, '.effect-card-open:not([aria-current], [aria-label$="edit stack"])');
    await page.waitForFunction((el) => el.closest('[aria-current="true"]') !== null, picture, { timeout: 5000 });
  } else if (state.name === "builder" && state.state === "renaming") {
    await addLayer(page);
    await page.locator("[data-bar-primary]").click({ timeout: 5000 });
    await page.getByRole("dialog", { name: "Name the stack" }).waitFor({ timeout: 5000 });
  } else if (state.name === "scenes" && state.state === "renaming") {
    await openSceneRename(page);
    await page.locator('input[aria-label="Scene name"]:visible').waitFor({ timeout: 5000 });
  } else if (state.state === "long-scene") {
    await openSceneRename(page);
    const field = page.locator('input[aria-label="Scene name"]:visible');
    await field.fill(LONG_SCENE, { timeout: 5000 });
    await field.press("Enter");
    await page.waitForSelector(`.strip-swatch[aria-label="${LONG_SCENE}"]`, { state: "attached", timeout: 10000 });
  } else if (state.name === "fans" && (state.state === "dirty" || state.state === "sticky")) {
    // A header's mode that the saved profile does not hold. Fans draws no dirty mark (#586 R7).
    const fixed = page.locator("main").getByRole("radio", { name: "Fixed %" }).first();
    // The headers are a table on a wide page and cards on a narrow one, which opens no header
    // until one is tapped.
    await page.locator("main .fan-table, main .fan-card").first().waitFor({ timeout: 5000 });
    if (!(await fixed.isVisible())) await page.locator("main .fan-card").first().click({ timeout: 5000 });
    await fixed.click({ timeout: 5000 });
    if (state.state === "sticky") await scrollBottom(page);
    else await scrollHome(page);
  } else if (state.state === "sticky" && state.name === "peripherals") {
    await stageChange(page);
    await page.locator(".strip-inner [data-bar-primary]").waitFor({ timeout: 5000 });
    await scrollBottom(page);
  } else if (state.state === "regrow") {
    await page.setViewportSize(REGROW.narrow);
    await page.waitForFunction(() => document.querySelector("[data-bar-user-title]")?.textContent?.includes("…"), { timeout: 5000 });
    await page.setViewportSize(REGROW.wide);
  } else if (state.state === "overflow") {
    // Peripherals has keys in its bar only while a change is staged.
    if (state.name === "peripherals") await stageChange(page);
    await page.locator(".strip-inner [data-bar-primary]").waitFor({ timeout: 5000 });
    await page.waitForTimeout(250);
    // The overflow key is there only when something did not fit; a bar that holds everything has none.
    const more = page.getByRole("button", { name: "More page actions" });
    if (await more.isVisible()) {
      await more.click({ timeout: 5000 });
      await page.getByRole("dialog", { name: "More page actions" }).waitFor({ timeout: 5000 });
    }
  } else if (state.state === "pending" && state.name === "peripherals") {
    await stageChange(page);
    await page.locator(".strip-inner [data-bar-primary]").waitFor({ timeout: 5000 });
  } else if (state.state === "palette") {
    await page.keyboard.press("Control+k");
    await page.waitForSelector(".cmdk", { timeout: 5000 });
  } else if (state.state === "popover") {
    await page.locator(".strip-mark").first().click({ timeout: 5000 });
    await page.waitForSelector(".strip-details", { timeout: 5000 });
  }
}

async function main() {
  if (!fs.existsSync(path.join(out, "index.html"))) throw new Error("static export not found; run npm --prefix app/web run build first");
  const require = createRequire(path.join(repo, "tools", "poison-compare", "js", "package.json"));
  const { chromium } = require("playwright");
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  let channel = "chromium";
  await browserTurn();
  try { browser = await chromium.launch({ headless: true }); }
  catch { channel = "chrome"; browser = await chromium.launch({ headless: true, channel: "chrome" }); }
  console.log(`bar-check: browser channel ${channel}`);
  if (mutation) console.log(`bar-check: mutation ${mutation} is planted: this run must fail`);
  const failures = [];
  const widths = [];
  let checks = 0;
  const note = (raw, state, size, scheme, extra = [], probe = null) => {
    const m = plant(raw);
    const bad = [...judge(m, state), ...extra];
    checks++;
    widths.push({ page: state.name, state: state.state, size: `${size.w}x${size.h}`, theme: scheme, ...m, probe });    const summary = `strip ${m.stripW}px, title ${m.title?.w ?? "-"}px, primary ${m.primary?.w ?? "-"}px, clips ${m.clip.length}, scroll ${m.docHidden}`;
    console.log(`${bad.length ? "FAIL" : "ok  "} ${size.w}x${size.h} ${scheme} ${state.name}/${state.state}  [${summary}]`);
    for (const b of bad) {
      console.error(`       - ${b}`);
      failures.push(`${size.w}x${size.h} ${scheme} ${b}`);
    }
  };
  try {
    // Each size and scheme is a browser context of its own, so they are walked side by side.
    const queue = walks(CHECK_SIZES, flag("--shard"));
    if (queue.length === 0) throw new Error("nothing to check: --sizes and --shard leave no size and theme pair");
    // A loading state is measured twice: while it loads, and after.
    const planned = queue.length * CHECK_STATES.reduce((n, s) => n + (s.state === "loading" ? 2 : 1), 0);
    const walk = async ({ size, scheme }) => {
      const ctx = await browser.newContext({
        viewport: { width: size.w, height: size.h }, colorScheme: scheme, deviceScaleFactor: 1,
      });
      await ctx.addInitScript((s) => {
        try {
          localStorage.setItem("canvas-rgb.theme", s);
          sessionStorage.setItem("canvas-rgb.launch", "bar-check");
          localStorage.setItem("canvas-rgb.onboarding-later", "bar-check");
          localStorage.setItem("canvas-rgb.chains-later", "bar-check");
          localStorage.setItem("canvas-rgb.demo-onboarded", "1");
        } catch { /* storage blocked */ }
      }, scheme);
      await ctx.addInitScript(RECORD_PRESSES);
      const page = await ctx.newPage();
      for (const state of CHECK_STATES) {
        let url = state.url;
        if (mutation === "mutate-fixture") url = MUTATIONS[mutation].url(url);
        await page.goto(base + url, { waitUntil: "load" });
        await page.evaluate(() => document.fonts.ready);
        if (state.state === "loading") {
          note(await page.evaluate(MEASURE), state, size, scheme);
        }
        // B3: a state that cannot be driven is a failure, never a silent pass.
        // The scene rename is the one typed in the bar. The builder's is a dialog, opened after a
        // layer is added, and that adds keys to the bar.
        const inlineRename = state.name === "scenes" && state.state === "renaming";
        const firstEdit = state.name === "builder" && state.state === "dirty";
        let before = null;
        let keys = null;
        try {
          await page.waitForFunction(() => document.querySelector('[data-live="on"]') !== null, { timeout: 10000 });
          if (inlineRename) {
            await page.waitForTimeout(350);
            before = await titleAt(page);
          }
          if (firstEdit) {
            await page.waitForTimeout(350);
            keys = await keysAt(page);
          }
          await driveState(page, state);
        } catch (e) {
          note(await page.evaluate(MEASURE), state, size, scheme, [
            `${state.name}/${state.state}: state could not be driven: ${String(e).slice(0, 400)}\n         the page: ${JSON.stringify(await page.evaluate(PAGE_AT_MISS))}`,
          ]);
          continue;
        }
        await page.waitForTimeout(350);
        const mut = MUTATIONS[mutation];
        if (mut?.css) await page.addStyleTag({ content: mut.css });
        if (mut?.js) await page.evaluate(mut.js);
        if (shotsDir) {
          fs.mkdirSync(shotsDir, { recursive: true });
          await page.screenshot({ path: path.join(shotsDir, `${state.name}-${state.state}-${size.w}x${size.h}-${scheme}.png`) });
        }
        const m = await page.evaluate(MEASURE);
        const extra = [];
        if (inlineRename) {
          const after = await titleAt(page);
          if (!before || !after) extra.push(`${state.name}/${state.state}: the title could not be measured`);
          else m.titleMoved = Math.round(Math.max(Math.abs(after.x - before.x), Math.abs(after.y - before.y)));
        }
        if (firstEdit) {
          const after = await keysAt(page);
          if (!keys || keys.includes(null) || after.includes(null)) extra.push(`${state.name}/${state.state}: Undo, Redo and Save could not be measured`);
          else m.keysMoved = Math.round(Math.max(...after.map((x, i) => Math.abs(x - keys[i]))));
        }
        note(m, state, size, scheme, extra, await page.evaluate(PROBE));
        if (state.state === "regrow") await page.setViewportSize({ width: size.w, height: size.h });
      }
      await ctx.close();
    };
    await Promise.all(Array.from({ length: WORKERS }, async () => {
      for (let next = queue.shift(); next; next = queue.shift()) await walk(next);
    }));
    // A walk that ended early must not read as a pass.
    if (checks < planned) failures.push(`only ${checks} of at least ${planned} measurements were taken`);
  } finally {
    await browser.close();
    server.close();
  }
  fs.mkdirSync(reportDir, { recursive: true });
  fs.writeFileSync(path.join(reportDir, "widths.json"), JSON.stringify(widths, null, 2));
  console.log(`\n${checks} measurements, ${failures.length} failures; widths: .build/bar-check/widths.json`);
  if (failures.length || checks === 0) process.exitCode = 1;
  if (mutation && failures.length === 0) { console.error(`bar-check: mutation ${mutation} did not fail the check`); process.exitCode = 1; }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((e) => { console.error(e); process.exit(2); });
}
