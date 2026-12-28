// The spacing rules of docs/ui-rules.md, measured in a real browser. No dependency: it starts the
// Edge or Chrome that is installed and talks to it over the DevTools protocol, which is the engine
// the app's own window (WebView2) uses.
//
// It serves the static export (app/web/out) on loopback, opens every row of VIEWS at every size of
// tools/ui-sizes.mjs in both colour schemes, and reports, with the element named:
//   - dead-space: something nobody can see (visibility hidden, an empty box, a transparent edge)
//     that holds room. The test is direct: the thing is folded away, and if anything visible moves
//     up, or its card gets shorter, by MOVE_PX or more, the room was dead;
//   - indent: a line of a card that starts a few px in from the card's own left edge, with nothing
//     drawn that explains it;
//   - moved: a control that moved while it was being used (the STEPS of a row press or type
//     something and name what must stay put).
// A row that cannot be opened, or that measures no card, fails: nothing measured is not a pass.
//
//   node tools/ui-check.mjs                         every row, size and scheme (after a web build)
//   node tools/ui-check.mjs --views fans,updates    fewer rows, by name or prefix
//   node tools/ui-check.mjs --sizes 1440x900        fewer sizes
//   node tools/ui-check.mjs --shard 1/3             a third of the pages (CI)
//   node tools/ui-check.mjs --shots <dir>           save a picture of every page it opens
//   node tools/ui-check.mjs --mutate                plant one of each fault: every page must report it
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { SIZES_FLAG } from "./ui-sizes.mjs";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const flag = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const out = path.resolve(flag("--out") ?? path.join(repo, "app", "web", "out"));
const mutate = args.includes("--mutate");
const shots = flag("--shots");
const PAGES = 6; // tabs at work at once
const WAIT_MS = 15000;
const MOVE_PX = 6;

const VIEWS = [
  { name: "scenes", url: "/" },
  { name: "scenes-group", url: "/", steps: [{ clickIn: "[data-testid=group-row]" }] },
  { name: "effects", url: "/effects/" },
  { name: "effects-new", url: "/effects/?state=html,stock", steps: [{ click: "New effect" }, { click: "HTML effect" }] },
  { name: "effects-preset", url: "/effects/", steps: [{ clickIn: ".preset-chips" }, { key: "ArrowRight", on: ".rd-eff-inspector [role=slider]", still: ".rd-eff-inspector [role=slider]" }] },
  { name: "effects-stack", url: "/effects/?stack=Sunset%20glow&state=complete,stack" },
  { name: "effects-import-taken", url: "/effects/?state=import-name-taken", steps: [{ drop: "ink-drop.html", on: ".rd-effects" }] },
  {
    name: "stack-pack-plain",
    url: "/effects/?state=stack,stack-pack-plain",
    steps: [{
      drop: "sunset.canvas-stack.json",
      type: "application/json",
      text: JSON.stringify({
        format: "canvas-rgb-stack",
        format_version: 1,
        stack: { id: "stack:Ocean glow", layers: [{ id: "l1", name: "Waves", effect: "html:ocean", props: {}, area: { kind: "canvas" }, blend: "normal", opacity: 100, visible: true }] },
        effects: [{ file_name: "ocean.html", html: "<title>Ocean</title><script></script>" }],
        presets: {},
      }),
      on: ".rd-effects",
    }],
  },
  {
    name: "stack-pack-taken",
    url: "/effects/?state=stack,stack-pack-taken",
    steps: [{
      drop: "sunset.canvas-stack.json",
      type: "application/json",
      text: JSON.stringify({
        format: "canvas-rgb-stack",
        format_version: 1,
        stack: { id: "stack:Sunset glow", layers: [{ id: "l1", name: "Sky", effect: "html:sky", props: {}, area: { kind: "canvas" }, blend: "normal", opacity: 100, visible: true }] },
        effects: [{ file_name: "sky.html", html: "<title>Sky</title><script></script>" }],
        presets: { "html:sky": [{ name: "Dusk", props: {} }] },
      }),
      on: ".rd-effects",
    }],
  },
  {
    name: "stack-pack-missing-area",
    url: "/effects/?state=stack,stack-pack-missing-area",
    steps: [{
      drop: "keys.canvas-stack.json",
      type: "application/json",
      text: JSON.stringify({
        format: "canvas-rgb-stack",
        format_version: 1,
        stack: { id: "stack:Keys glow", layers: [{ id: "l1", name: "Keys", effect: "solid", props: {}, area: { kind: "device", device_kind: "keyboard" }, blend: "normal", opacity: 100, visible: true }] },
        effects: [],
        presets: {},
      }),
      on: ".rd-effects",
    }],
  },
  {
    name: "stack-pack-refused",
    url: "/effects/?state=stack,stack-pack-refused",
    steps: [{
      drop: "future.canvas-stack.json",
      type: "application/json",
      text: JSON.stringify({
        format: "canvas-rgb-stack",
        format_version: 2,
        stack: { id: "stack:Future", layers: [] },
        effects: [],
        presets: {},
      }),
      on: ".rd-effects",
    }],
  },
  { name: "effects-import-findings", url: "/effects/?state=import-findings", steps: [{ drop: "notes.html", on: ".rd-effects" }] },
  { name: "effects-import-clash", url: "/effects/?state=import-findings-clash", steps: [{ drop: "ink-drop.html", on: ".rd-effects" }] },
  { name: "effects-import-many", url: "/effects/?state=import-findings-many", steps: [{ drop: "many.html", on: ".rd-effects" }] },
  { name: "effects-import-refused", url: "/effects/?state=import-refused,import-findings", steps: [{ drop: "full.html", on: ".rd-effects" }, { drop: "notes.html", on: ".rd-effects" }] },
  { name: "effects-export", url: "/effects/?state=html", steps: [{ store: "canvas-rgb.effect-draft.html:fixture-sample", value: null }, { click: "Sample HTML" }, { click: "Export" }] },
  { name: "effects-export-unsaved", url: "/effects/?state=html", steps: [{ store: "canvas-rgb.effect-draft.html:fixture-sample", value: JSON.stringify({ source: "newer", at: 0 }) }, { click: "Sample HTML" }, { click: "Export" }] },
  { name: "devices", url: "/devices/?state=complete,chains" },
  { name: "devices-untested-off", url: "/devices/?state=complete,chains,untested-off" },
  { name: "devices-untested-on", url: "/devices/?state=complete,chains,untested-on" },
  { name: "devices-untested-blocked", url: "/devices/?state=complete,chains,untested-blocked" },
  { name: "devices-untested-changed", url: "/devices/?state=complete,chains,untested-changed" },
  { name: "devices-untested-unplugged", url: "/devices/?state=complete,chains,untested-unplugged" },
  { name: "devices-untested-second", url: "/devices/?state=complete,chains,untested-second" },
  { name: "devices-untested-error", url: "/devices/?state=complete,chains,untested-error" },
  { name: "displays", url: "/displays/" },
  { name: "peripherals", url: "/peripherals/" },
  { name: "peripherals-read", url: "/peripherals/?state=reads-on" },
  { name: "peripherals-connections", url: "/peripherals/?state=reads-on", steps: [{ click: "Connected over 2.4G receiver", still: ".peripheral-detail" }] },
  { name: "peripherals-pad-receiver", url: "/peripherals/?state=reads-on,pad-receiver" },
  { name: "peripherals-pad-connections", url: "/peripherals/?state=reads-on,pad-receiver", steps: [{ click: "Connected over 2.4G receiver or cable", still: ".peripheral-detail" }] },
  { name: "peripherals-pad-bluetooth", url: "/peripherals/?state=reads-on,pad-bluetooth" },
  { name: "peripherals-pad-offline", url: "/peripherals/?state=reads-on,pad-offline" },
  { name: "peripherals-pad-no-profile", url: "/peripherals/?state=writes-on,pad-no-profile" },
  { name: "peripherals-pad-no-profile-asking", url: "/peripherals/?state=writes-on,pad-no-profile", steps: [{ click: "Create a profile", still: ".peripheral-detail" }] },
  { name: "peripherals-pad-no-profile-created", url: "/peripherals/?state=writes-on,pad-no-profile", steps: [{ click: "Create a profile" }, { click: "Create profile" }] },
  { name: "fans", url: "/fans/" },
  { name: "fans-ticked", url: "/fans/", steps: [{ click: "Select CPU fan", still: ".fan-table tbody tr" }] },
  { name: "fans-write", url: "/fans/", steps: [{ key: "ArrowUp", on: "[aria-label='Point 2 temperature']", still: ".curve-rows" }] },
  { name: "fans-refused", url: "/fans/?state=save-error", steps: [{ key: "ArrowUp", on: "[aria-label='Point 2 temperature']", still: ".curve-rows" }] },
  { name: "fans-read-only", url: "/fans/?state=fan-read-only" },
  { name: "fans-test-intro", url: "/fans/?state=fan-test-listed", steps: [{ click: "Test my fans" }] },
  { name: "fans-test-ready", url: "/fans/?state=fan-test-ready" },
  { name: "fans-test-measuring", url: "/fans/?state=fan-test-measuring", busy: true },
  { name: "fans-test-spinning", url: "/fans/?state=fan-test-spinning", busy: true },
  { name: "fans-test-restoring", url: "/fans/?state=fan-test-restoring", busy: true },
  { name: "fans-test-final-watch", url: "/fans/?state=fan-test-final-watch", busy: true },
  { name: "fans-test-asking", url: "/fans/?state=fan-test-asking" },
  { name: "fans-test-asking-rail", url: "/fans/?state=fan-test-asking", minWidth: 1100, steps: [{ click: "System" }] },
  { name: "fans-test-done", url: "/fans/?state=fan-test-done" },
  { name: "fans-test-done-none", url: "/fans/?state=fan-test-done-none" },
  { name: "fans-test-stopped", url: "/fans/?state=fan-test-stopped" },
  { name: "fans-test-blind", url: "/fans/?state=fan-test-blind" },
  { name: "fans-test-no-return", url: "/fans/?state=fan-test-no-return" },
  { name: "fans-test-ineligible", url: "/fans/?state=fan-test-ineligible" },
  { name: "fans-test-silent", url: "/fans/?state=fan-test-silent", waitMs: 1400 },
  { name: "settings", url: "/settings/" },
  { name: "updates-current", url: "/updates/?update=up-to-date" },
  { name: "updates-available", url: "/updates/?update=available" },
  { name: "updates-failed", url: "/updates/?update=install-failed" },
  { name: "updates-down", url: "/updates/?state=daemon-down&update=available" },
  { name: "updates-go-back", url: "/updates/?update=go-back" },
  { name: "updates-go-back-offer", url: "/updates/?update=go-back-offer" },
  { name: "updates-back-downloading", url: "/updates/?update=back-downloading", busy: true },
  { name: "updates-back-checking", url: "/updates/?update=back-checking", busy: true },
  { name: "updates-back-starting", url: "/updates/?update=back-starting", busy: true },
  { name: "updates-back-declined", url: "/updates/?update=back-declined" },
  { name: "updates-back-offline", url: "/updates/?update=back-offline" },
  { name: "updates-back-signature", url: "/updates/?update=back-signature" },
  { name: "updates-back-failed", url: "/updates/?update=back-failed" },
  { name: "updates-went-back", url: "/updates/?update=went-back" },
  { name: "updates-go-back-question", url: "/updates/?update=go-back", steps: [{ click: "Go back to 0.1.0", still: ".rd-updates-grid" }] },
  { name: "updates-go-back-no-copy", url: "/updates/?update=go-back-no-copy", steps: [{ click: "Go back to 0.1.0", still: ".rd-updates-grid" }] },
  { name: "updates-go-back-down", url: "/updates/?state=daemon-down&update=go-back" },
  { name: "help", url: "/help/" },
  { name: "help-found-typical", url: "/help/?state=hardware-typical#found-hardware" },
  { name: "help-found-stranger", url: "/help/?state=hardware-stranger#found-hardware" },
  { name: "help-found-many", url: "/help/?state=hardware-many#found-hardware" },
  { name: "setup-found-typical", url: "/?state=hardware-typical", preStore: { "canvas-rgb.setup-offered": "ui-check", "canvas-rgb.hello-seen": "1", "canvas-rgb.chains-later": "ui-check" } },
  { name: "setup-found-stranger", url: "/?state=hardware-stranger", preStore: { "canvas-rgb.setup-offered": "ui-check", "canvas-rgb.hello-seen": "1", "canvas-rgb.chains-later": "ui-check" } },
  { name: "setup-found-many", url: "/?state=hardware-many", preStore: { "canvas-rgb.setup-offered": "ui-check", "canvas-rgb.hello-seen": "1", "canvas-rgb.chains-later": "ui-check" } },
  { name: "help-unknown-one", url: "/help/?state=unknown-one#checklist" },
  { name: "help-unknown-eight", url: "/help/?state=unknown-eight#checklist" },
  { name: "help-unknown-preview", url: "/help/?state=unknown-one#checklist", steps: [{ click: "Send a request" }] },
  { name: "help-unknown-bt-preview", url: "/help/?state=unknown-bt#checklist", steps: [{ click: "Send a request" }] },
];

// Room that is held on purpose, each with its reason. A line that no longer matches anything fails,
// so the list only shrinks.
const ALLOWED = [
  { kind: "dead-space", el: "hot-sizer", why: "the Reset key's height beside the word \"automatic\": setting a limit swaps the word for the key, and the chart under it must not move" },
];

const MIME = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".woff2": "font/woff2", ".svg": "image/svg+xml", ".png": "image/png", ".txt": "text/plain" };
const server = http.createServer((req, res) => {
  let file = path.join(out, decodeURIComponent(req.url.split("?")[0]));
  if (file.startsWith(out) && fs.existsSync(file) && fs.statSync(file).isDirectory()) file = path.join(file, "index.html");
  if (!file.startsWith(out) || !fs.existsSync(file)) return void res.writeHead(404).end();
  res.writeHead(200, { "content-type": MIME[path.extname(file)] ?? "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
// Node closes an idle connection after 5 s, and a request sent on it at that moment is lost.
server.keepAliveTimeout = 0;

function browserPath() {
  const roots = [process.env["ProgramFiles(x86)"], process.env.ProgramFiles, process.env.LOCALAPPDATA].filter(Boolean);
  const linux = ["/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/microsoft-edge"].find((p) => fs.existsSync(p));
  if (linux) return linux;
  const names = ["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"];
  const found = names.flatMap((n) => roots.map((r) => path.join(r, n))).find((p) => fs.existsSync(p));
  if (!found) throw new Error("neither Edge nor Chrome is installed");
  return found;
}

/** Starts the browser with a profile of its own and gives back one `send` over its socket. */
async function launch() {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "ui-check-"));
  const child = spawn(browserPath(), ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--hide-scrollbars=false", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  const url = await new Promise((resolve, reject) => {
    let text = "";
    const late = setTimeout(() => reject(new Error("the browser did not start in 20 s")), 20000);
    child.stderr.on("data", (d) => {
      const at = /DevTools listening on (ws:\S+)/.exec((text += d))?.[1];
      if (at) resolve((clearTimeout(late), at));
    });
    child.on("exit", (code) => reject(new Error(`the browser ended with ${code}`)));
  });
  const ws = new WebSocket(url);
  await new Promise((resolve, reject) => ((ws.onopen = resolve), (ws.onerror = () => reject(new Error("no DevTools socket")))));
  let id = 0;
  const waiting = new Map();
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    const w = waiting.get(m.id);
    if (!w) return;
    waiting.delete(m.id);
    if (m.error) w.reject(new Error(`${w.method}: ${m.error.message}`));
    else w.resolve(m.result);
  };
  // A browser that is gone answers nothing: whatever still waits for it fails now, and so does
  // whatever is asked later. Without this the script waits for ever, and its own server keeps it up.
  ws.onclose = () => {
    for (const w of waiting.values()) w.reject(new Error(`${w.method}: the browser is gone`));
    waiting.clear();
  };
  const send = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      if (ws.readyState !== WebSocket.OPEN) return void reject(new Error(`${method}: the browser is gone`));
      waiting.set(++id, { resolve, reject, method });
      ws.send(JSON.stringify({ id, method, params, sessionId }));
    });
  const close = async () => {
    const gone = child.exitCode !== null || child.signalCode !== null ? null : new Promise((r) => child.once("exit", r));
    await send("Browser.close").catch(() => {});
    await gone;
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  };
  return { send, close };
}

/** Everything that runs inside the page. */
function inPage() {
  const css = (e) => getComputedStyle(e);
  const drawn = (e) => {
    for (let x = e; x && x !== document.documentElement; x = x.parentElement) {
      const c = css(x);
      if (c.display === "none" || c.visibility === "hidden" || +c.opacity < 0.02) return false;
    }
    return true;
  };
  const clear = (v) => v === "transparent" || /^rgba\(.*, 0\)$/.test(v);
  const painted = (e) => {
    const c = css(e);
    if (e instanceof SVGElement || /^(CANVAS|IMG|INPUT|TEXTAREA|IFRAME|HR)$/.test(e.tagName)) return true;
    if (!clear(c.backgroundColor) || c.backgroundImage !== "none" || c.boxShadow !== "none") return true;
    return ["Top", "Right", "Bottom", "Left"].some((s) => parseFloat(c[`border${s}Width`]) > 0 && !clear(c[`border${s}Color`]));
  };
  const name = (e) => {
    const cls = [...e.classList].map((c) => c.replace(/^[A-Za-z0-9-]{5,}?_/, "")).join(".");
    return e.tagName.toLowerCase() + (cls ? `.${cls}` : "");
  };
  const frame = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  const cards = () => [...document.querySelectorAll(".panel, [data-testid=group-row], [role=dialog]")].filter((e) => drawn(e) && e.getBoundingClientRect().height > 20);
  const marks = (root) => [...root.querySelectorAll("*")].filter((e) => (e.childElementCount === 0 || painted(e)) && drawn(e) && (painted(e) || e.textContent.trim()));

  const wordsTall = (e) => {
    const range = document.createRange();
    range.selectNodeContents(e);
    return range.getBoundingClientRect().height;
  };

  function deadSpace() {
    const hits = [];
    for (const card of cards()) {
      for (const e of card.querySelectorAll("*")) {
        if (e instanceof SVGElement) continue;
        const c = css(e);
        const r = e.getBoundingClientRect();
        if (r.height < 4 || c.position === "absolute" || c.position === "fixed" || c.display === "inline" || c.display.startsWith("table")) continue;
        const unseen = c.visibility === "hidden" && css(e.parentElement).visibility !== "hidden" && drawn(e.parentElement);
        const empty = !painted(e) && !e.textContent.trim() && !e.querySelector("svg, canvas, img, input, textarea, iframe") && ![...e.querySelectorAll("*")].some(painted) && drawn(e);
        if (!unseen && !empty) continue;
        // A stack of labels in one cell, one shown: its words are as tall, so it holds the room
        // itself. The words are measured and not the box, which the cell stretches.
        const held = [...e.parentElement.children].some((o) => {
          const q = o.getBoundingClientRect();
          return o !== e && drawn(o) && wordsTall(o) >= r.height * 0.75 && q.top < r.bottom && q.bottom > r.top && q.left < r.right && q.right > r.left;
        });
        if (held) continue;
        if (empty && e.parentElement !== card && hits.some((h) => h.node.contains(e))) continue;
        const near = marks(card).filter((m) => !e.contains(m) && !m.contains(e));
        const before = near.map((m) => m.getBoundingClientRect().top);
        const tall = card.getBoundingClientRect().height;
        const style = e.getAttribute("style");
        e.style.cssText += ";height:0!important;min-height:0!important;padding-block:0!important;margin-block:0!important;border-block-width:0!important;overflow:hidden!important;transition:none!important";
        const shift = Math.max(0, ...near.map((m, i) => Math.abs(before[i] - m.getBoundingClientRect().top)));
        const shorter = tall - card.getBoundingClientRect().height;
        if (style === null) e.removeAttribute("style");
        else e.setAttribute("style", style);
        const px = Math.round(Math.max(shift, shorter));
        if (px >= window.__MOVE) hits.push({ node: e, kind: "dead-space", el: name(e), px, text: e.textContent.trim().slice(0, 50) });
      }
    }
    return hits.map(({ node, ...h }) => h);
  }

  function indents() {
    const hits = [];
    for (const card of cards()) {
      if (!card.matches(".panel")) continue;
      const left = card.getBoundingClientRect().left + parseFloat(css(card).borderLeftWidth) + parseFloat(css(card).paddingLeft);
      for (const row of card.children) {
        if (!drawn(row) || row.matches(".panel-head") || [...row.querySelectorAll("*"), row].some((e) => painted(e) && e.getBoundingClientRect().left <= left + 2)) continue;
        const c = css(row);
        const inset = parseFloat(c.paddingLeft) + parseFloat(c.marginLeft) + parseFloat(c.borderLeftWidth);
        if (inset >= 3) hits.push({ kind: "indent", el: name(row), px: Math.round(inset), text: row.textContent.trim().slice(0, 50) });
      }
    }
    return hits;
  }

  window.__lost = [];
  window.addEventListener("error", (e) => e.target instanceof HTMLScriptElement && window.__lost.push(e.target.getAttribute("src")), true);

  /** What the page is still waiting for, in words; empty when it has settled. */
  // `busy`: the row is a state whose own key stays busy, so a busy button is not waited for.
  const waiting = (busy) => {
    const why = [];
    if (document.readyState !== "complete") why.push(`document ${document.readyState}`);
    // A stylesheet whose connection dropped leaves the page unstyled, and "complete" all the same.
    // The browser gives it a sheet whose rules cannot be read.
    const styled = (l) => {
      try {
        return l.sheet.cssRules.length > 0;
      } catch {
        return false;
      }
    };
    for (const l of document.querySelectorAll('link[rel="stylesheet"]')) if (!styled(l)) why.push(`stylesheet ${l.getAttribute("href")}`);
    // Without one of its scripts a page keeps the loading state it was built with.
    for (const src of window.__lost) why.push(`script ${src}`);
    if (document.fonts.status !== "loaded") why.push(`fonts ${document.fonts.status}`);
    for (const e of document.querySelectorAll('[data-state="loading"], [aria-busy="true"]')) if (!(busy && e.matches("button"))) why.push(`loading ${name(e)}`);
    if (cards().length === 0) why.push("no card");
    for (const a of document.getAnimations()) {
      if (a.playState === "finished" || a.effect?.getTiming().iterations === Infinity) continue;
      why.push(`${a.playState} animation ${a.animationName ?? a.transitionProperty ?? ""} on ${a.effect?.target ? name(a.effect.target) : "nothing"}`);
    }
    return why;
  };

  const pick = (step) => {
    if (step.on) return document.querySelector(step.on);
    if (step.clickIn) return document.querySelector(`${step.clickIn} button`);
    return [...document.querySelectorAll("button, [role=checkbox], [role=radio], a")].find((b) => drawn(b) && (b.getAttribute("aria-label") ?? b.textContent).trim() === step.click);
  };
  // Every box above or beside `e`, up to the page, with where it is: what pushed `e` is one of them.
  const boxesAbove = (e) => {
    const all = new Map();
    for (; e && e !== document.body; e = e.parentElement) {
      for (let b = e.previousElementSibling; b; b = b.previousElementSibling) {
        const r = b.getBoundingClientRect();
        all.set(b, { height: Math.round(r.height), words: `${name(b)} "${b.textContent.trim().slice(0, 120)}"` });
      }
    }
    return all;
  };
  window.__ui = {
    waiting,
    count: () => cards().length,
    measure: () => [...deadSpace(), ...indents()],
    /** Brings the step's control into view, focuses it, and notes where the thing that must stay is. */
    aim: async (step) => {
      const e = pick(step);
      if (!e) return null;
      e.scrollIntoView({ block: "nearest" });
      e.focus({ preventScroll: true });
      await frame();
      const r = e.getBoundingClientRect();
      window.__still = step.still ? document.querySelector(step.still) : null;
      window.__was = window.__still?.getBoundingClientRect().top;
      window.__worst = 0;
      window.__pushed = "";
      const before = window.__still ? boxesAbove(window.__still) : new Map();
      const watch = () => {
        if (!window.__still) return;
        window.__worst = Math.max(window.__worst, Math.abs(window.__still.getBoundingClientRect().top - window.__was));
        if (window.__worst > 1 && !window.__pushed) {
          const changed = [...boxesAbove(window.__still)].filter(([b, now]) => before.get(b)?.height !== now.height);
          window.__pushed = changed.map(([b, now]) => `${before.get(b)?.height ?? "new"} -> ${now.height}px ${now.words}`).join("; ") || "no box above it changed height: it scrolled";
        }
        window.__watching = requestAnimationFrame(watch);
      };
      watch();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2, still: !step.still || !!window.__still };
    },
    moved: () => (cancelAnimationFrame(window.__watching), Math.round(window.__worst * 10) / 10),
    plant: () => {
      const card = document.createElement("section");
      card.className = "panel";
      card.innerHTML = '<p style="margin:0">planted</p><div class="planted-room" style="visibility:hidden;height:40px">never said</div><p class="planted-indent" style="margin:0;padding-left:15px">indented</p>';
      cards()[0].parentElement.append(card);
    },
  };
  window.__MOVE = 6;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function run() {
  if (!fs.existsSync(path.join(out, "index.html"))) throw new Error("no static export: run the web build first");
  const only = flag("--views")?.split(",");
  const [part, parts] = (flag("--shard") ?? "1/1").split("/").map(Number);
  const sizes = (flag("--sizes") ?? SIZES_FLAG).split(",").map((s) => s.split("x").map(Number));
  const views = VIEWS.filter((v) => !only || only.some((o) => v.name === o || v.name.startsWith(`${o}-`)));
  if (views.length === 0) throw new Error(`--views names no row: ${VIEWS.map((v) => v.name).join(", ")}`);
  const jobs = sizes.flatMap(([w, h]) => ["dark", "light"].flatMap((scheme) => views.filter((view) => !view.minWidth || w >= view.minWidth).map((view) => ({ view, w, h, scheme })))).filter((_, i) => i % parts === part - 1);
  const total = jobs.length;
  if (shots) fs.mkdirSync(shots, { recursive: true });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const base = `http://127.0.0.1:${server.address().port}`;
  const { send, close } = await launch();
  const used = new Set();
  let failed = 0;
  let measured = 0;

  async function one({ view, w, h, scheme }) {
    const { browserContextId } = await send("Target.createBrowserContext");
    // Export starts a real download. Closing the window under one takes the whole browser down,
    // and a finished one lands in the Downloads folder of whoever runs this.
    await send("Browser.setDownloadBehavior", { behavior: "deny", browserContextId });
    const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const s = (method, params) => send(method, params, sessionId);
    const js = async (expression) => {
      const r = await s("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description?.split("\n")[0] ?? "page error");
      return r.result.value;
    };
    const settle = async (what) => {
      const until = Date.now() + WAIT_MS;
      let again = what === "the page";
      for (;;) {
        const why = await js(`window.__ui ? window.__ui.waiting(${view.busy === true}) : ["the page to load"]`).catch((e) => [e.message]);
        if (why.length === 0) return;
        if (again && (why.every((w) => w.startsWith("stylesheet ")) || why.some((w) => w.startsWith("script ")))) {
          again = false;
          console.log(`note ${view.name} ${w}x${h} ${scheme}: ${why.filter((w) => /^(stylesheet|script) /.test(w)).join("; ")} did not load, opened the page again`);
          // Not Page.navigate: to an address with a # it only scrolls, and the file stays lost.
          await s("Page.reload", { ignoreCache: true });
        }
        if (Date.now() > until) throw new Error(`${what} did not settle in ${WAIT_MS / 1000} s, still waiting for: ${why.slice(0, 5).join("; ")}`);
        await sleep(50);
      }
    };
    const bad = [];
    try {
      await s("Page.enable");
      await s("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1, mobile: false });
      await s("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: scheme }] });
      const extraStore = Object.entries(view.preStore ?? {}).map(([k, v]) => `localStorage.setItem(${JSON.stringify(k)},${JSON.stringify(v)});`).join("");
      const store = `try{localStorage.setItem("canvas-rgb.theme","${scheme}");localStorage.setItem("canvas-rgb.demo-onboarded","1");sessionStorage.setItem("canvas-rgb.launch","ui-check");localStorage.setItem("canvas-rgb.onboarding-later","ui-check");${extraStore}}catch{}`;
      await s("Page.addScriptToEvaluateOnNewDocument", { source: `${store};(${inPage})()` });
      await s("Page.navigate", { url: base + view.url });
      await settle("the page");
      if (view.waitMs) {
        await sleep(view.waitMs);
        await settle("the delayed state");
      }
      for (const step of view.steps ?? []) {
        // What an earlier visit left in the browser's storage; null takes it away.
        if (step.store) {
          await js(`(() => { const [k, v] = ${JSON.stringify([step.store, step.value])}; if (v === null) localStorage.removeItem(k); else localStorage.setItem(k, v); })()`);
          continue;
        }
        // A file dropped on the page, which no pointer step can do.
        if (step.drop) {
          const content = step.text ?? "<title>Ink Drop</title><script></script>";
          const mime = step.type ?? "text/html";
          await js(`(() => { const data = new DataTransfer(); data.items.add(new File([${JSON.stringify(content)}], ${JSON.stringify(step.drop)}, { type: ${JSON.stringify(mime)} })); document.querySelector(${JSON.stringify(step.on)}).dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: data })); })()`);
          await sleep(600);
          await settle(`the page after dropping ${step.drop}`);
          continue;
        }
        const at = await js(`window.__ui.aim(${JSON.stringify(step)})`);
        const label = step.click ?? step.on ?? step.clickIn;
        if (!at) throw new Error(`no control "${label}"`);
        if (!at.still) throw new Error(`"${step.still}" is not on the page`);
        if (step.key) for (const type of ["keyDown", "keyUp"]) await s("Input.dispatchKeyEvent", { type, key: step.key, code: step.key, windowsVirtualKeyCode: { ArrowUp: 38, ArrowRight: 39 }[step.key] });
        else for (const type of ["mousePressed", "mouseReleased"]) await s("Input.dispatchMouseEvent", { type, x: at.x, y: at.y, button: "left", clickCount: 1 });
        await sleep(600); // a write's answer, a refusal and the bar it opens all land inside this
        const moved = await js("window.__ui.moved()");
        if (moved > 1) bad.push({ kind: "moved", el: step.still, px: moved, text: `while using "${label}" (${await js("window.__pushed")})` });
        await settle(`the page after "${label}"`);
      }
      if (mutate) await js("window.__ui.plant()");
      if ((await js("window.__ui.count()")) === 0) throw new Error("no card on the page");
      const hits = await js("window.__ui.measure()");
      if (mutate) {
        bad.length = 0;
        if (!hits.some((x) => x.kind === "dead-space" && x.el.includes("planted-room"))) bad.push({ kind: "MISSED", el: "planted-room", px: 40, text: "" });
        if (!hits.some((x) => x.kind === "indent" && x.el.includes("planted-indent"))) bad.push({ kind: "MISSED", el: "planted-indent", px: 15, text: "" });
      } else {
        for (const x of hits) {
          const ok = ALLOWED.find((a) => a.kind === x.kind && x.el.includes(a.el));
          if (ok) used.add(ok);
          else bad.push(x);
        }
      }
      measured++;
      if (shots) {
        const { data } = await s("Page.captureScreenshot", { format: "png" });
        fs.writeFileSync(path.join(shots, `${view.name}-${w}x${h}-${scheme}.png`), Buffer.from(data, "base64"));
      }
    } catch (e) {
      bad.push({ kind: "not measured", el: view.name, px: 0, text: e.message });
    } finally {
      await send("Target.disposeBrowserContext", { browserContextId }).catch(() => {});
    }
    if (bad.length) failed++;
    for (const b of bad) console.log(`FAIL ${view.name} ${w}x${h} ${scheme}: ${b.kind} ${b.el} ${b.px}px ${b.text ? `"${b.text}"` : ""}`);
  }

  try {
    await Promise.all(Array.from({ length: PAGES }, async () => {
      for (let job; (job = jobs.shift()); ) await one(job);
    }));
  } finally {
    await close();
    server.close();
  }
  if (!mutate && !only && !flag("--sizes") && parts === 1)
    for (const a of ALLOWED) if (!used.has(a)) (failed++, console.log(`FAIL the allowance for ${a.el} matches nothing now: delete it`));
  console.log(`ui-check: ${measured} of ${total} pages measured, ${failed} failed${mutate ? " (mutation: every page must report the planted faults)" : ""}`);
  if (failed || measured !== total || total === 0) process.exitCode = 1;
}

await run();
