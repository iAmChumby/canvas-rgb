// Every piece of text the editor draws is in one of the two faces in tokens.css (issue #714).
//
// jsdom does not load stylesheets or resolve the cascade, so it cannot see a third-party sheet
// (sonner's system stack on the toast lane) or a `var()` that names nothing. This serves the static
// export (app/web/out), walks the views and overlays in headless Chromium, and fails when an element
// with text of its own (or a field, or its placeholder) computes a `font-family` other than --fu or
// --fm, or when a tooltip bubble or the toast lane is not in --fu.
//
// Every row names something only its own state draws (`see`), and waits for it before it measures,
// so a renamed `?state=` value or a page whose script never ran is a failure, not a pass.
//
// What it cannot see: native `title` tooltips (Windows draws them), the tray's native menu, and any
// state no row below opens.
//
// Usage (after `npm --prefix app/web run build`; needs `npm ci` in tools/poison-compare/js):
//   node tools/font-check.mjs                 exit 1 on any failure
//   node tools/font-check.mjs --out <dir>     measure another export (the fail-before run)
//   node tools/font-check.mjs --shots <dir>   also save a screenshot of every state

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { browserTurn } from "./browser-turn.mjs";
import { STATES, driveState } from "./bar-check.mjs";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const flag = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : null);
const out = path.resolve(flag("--out") ?? path.join(repo, "app", "web", "out"));
const shots = flag("--shots");

const T = 8000;
const click = (page, name) => page.getByRole("button", { name, exact: true }).first().click({ timeout: T });

// On a phone the code is behind its own key; a desktop draws it with the editor.
const showCode = async (page) => {
  await page.locator(".eff-editor").first().waitFor({ timeout: T });
  const key = page.getByRole("button", { name: "Show code", exact: true });
  if (await key.isVisible()) await key.click({ timeout: T });
};

// What each of bar-check's rows must show. A route is its own title in the bar.
const title = (words) => `.rd-title h1:text-is("${words}")`;
const SEE = {
  "devices/undo": 'button[aria-label^="Undo LED 1"]',
  "scenes/loaded": title("Scenes"), "effects/loaded": title("Effects"), "devices/loaded": title("Devices"),
  "displays/loaded": title("Displays"), "peripherals/loaded": title("Peripherals"), "fans/loaded": title("Fans"),
  "settings/loaded": title("Settings"), "help/loaded": title("Help and About"), "updates/loaded": title("Updates"),
  "credits/loaded": title("Credits"), "patterns/loaded": "text=No patterns yet",
  "builder/loaded": '.rd-layers', "builder/dirty": "[data-bar-primary][data-dirty='true']",
  "builder/renaming": "text=Name this stack",
  "peripherals/pending": "text=Polling rate (Hz)",
  "fans/dirty": 'main [role="radio"][aria-checked="true"]:has-text("Fixed %")',
  "scenes/renaming": 'input[aria-label="Scene name"]:visible',
  "command-palette/palette": ".cmdk", "status-popover/popover": ".strip-details",
};

// The states bar-check does not open: the overlays, the code editor and the daemon's bad days.
const EXTRA = [
  { name: "toast-updated", url: "/?update=updated&state=complete", see: '[data-sonner-toast]:has-text("Updated to") .notify-title .fig' },
  {
    name: "code-editor",
    see: ".cm-content",
    url: "/effects/?state=complete,html",
    drive: async (p) => {
      await click(p, "Sample HTML");
      await click(p, "Edit code");
      await showCode(p);
    },
  },
  {
    name: "code-editor-error",
    see: ".cm-tooltip",
    url: "/effects/?state=complete,html,source-error",
    drive: async (p) => {
      await click(p, "Sample HTML");
      await click(p, "Edit code");
      await showCode(p);
      await p.locator(".cm-lint-marker").first().hover({ timeout: 15000 });
    },
  },
  {
    name: "fans-source-list",
    see: ".listbox",
    url: "/fans/",
    drive: async (p) => {
      const curve = p.getByRole("radio", { name: "Curve" }).first();
      if (!(await curve.isVisible())) await p.locator("main .fan-card").first().click({ timeout: T });
      await curve.click({ timeout: T });
      await p.getByRole("combobox", { name: "CPU fan temperature source", exact: true }).click({ timeout: T });
    },
  },
  { name: "daemon-down", url: "/?state=daemon-down", see: "text=canvas-rgb is not answering" },
  { name: "engine-down", url: "/?state=engine-down", see: "text=rendering is stopped" },
  { name: "openrgb-down", url: "/devices/?state=openrgb-down", see: "text=OpenRGB is not connected." },
  // One device reports no zones: eight LEDs fewer than the demo's 582.
  { name: "device-empty", url: "/devices/?state=device-empty", see: "text=574 LEDs >> visible=true" },
  { name: "first-run", url: "/?state=first-run", see: "text=Set up your addressable RGB" },
  // A browser with nothing stored: the welcome.
  { name: "onboarding", url: "/", fresh: true, see: "text=Continue to setup" },
  { name: "conflict", url: "/?state=conflict", see: "text=SignalRGB is running" },
  // The app's own screens for a crash and an unknown address (#886).
  { name: "page-crash", url: "/displays/?state=page-crash", see: "text=This page stopped working." },
  { name: "app-crash", url: "/?state=app-crash", see: "text=The editor stopped working.", bare: true },
  { name: "not-found", url: "/no-such-page/", see: "text=There is no page at this address." },
  { name: "patterns-full", url: "/patterns/?state=patterns", see: "text=Intake" },
];

const SIZES = [{ w: 1440, h: 900 }, { w: 900, h: 600 }];

const MIME = {
  ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8", ".json": "application/json; charset=utf-8",
  ".png": "image/png", ".svg": "image/svg+xml", ".woff2": "font/woff2",
  ".woff": "font/woff", ".ico": "image/x-icon", ".txt": "text/plain; charset=utf-8",
};

const server = http.createServer((req, res) => {
  let file = path.join(out, decodeURIComponent((req.url ?? "/").split("?")[0]));
  if (fs.existsSync(path.join(file, "index.html"))) file = path.join(file, "index.html");
  if (!file.startsWith(out) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    // An unknown address gets the export's 404 page, so its row measures the real screen.
    const missing = path.join(out, "404.html");
    const page = fs.existsSync(missing);
    res.writeHead(404, { "content-type": page ? MIME[".html"] : "text/plain" });
    res.end(page ? fs.readFileSync(missing) : "not found");
    return;
  }
  res.writeHead(200, { "content-type": MIME[path.extname(file)] ?? "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});

/** Runs in the page. */
function measure() {
  const probe = document.createElement("span");
  document.body.appendChild(probe);
  const stack = (name) => {
    probe.style.fontFamily = `var(${name})`;
    return getComputedStyle(probe).fontFamily;
  };
  const fu = stack("--fu");
  const fm = stack("--fm");
  probe.remove();
  const where = (el) => {
    const cls = String(el.getAttribute("class") ?? "").trim().split(/\s+/).filter(Boolean).slice(0, 2).map((c) => `.${c}`).join("");
    return `${el.tagName.toLowerCase()}${cls}`;
  };
  const bad = [];
  let read = 0;
  for (const el of document.body.querySelectorAll("*")) {
    if (el.closest("script, style, noscript, next-route-announcer")) continue;
    const text = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.nodeValue).join("").trim();
    const field = el.matches("input:not([type=hidden]), textarea, select");
    // Held to --fu whatever they sit in: a bubble or a toast is the app's voice, not its host's.
    const overlay = el.matches(".tip-bubble, [data-sonner-toaster]");
    const pane = el.matches(".cm-content");
    if ((!text && !field && !overlay && !pane) || el.closest("[hidden]")) continue;
    read += 1;
    const cs = getComputedStyle(el);
    const family = cs.fontFamily;
    // Code is read in columns: the code pane and a preformatted block are the mono face.
    const code = el.matches("pre, code, .cm-content, .cm-content *");
    const ok = overlay ? family === fu : code ? family === fm : family === fu || family === fm;
    if (!ok) bad.push({ el: where(el), text: (text || el.getAttribute("placeholder") || "").slice(0, 30), family });
    if (field && el.getAttribute("placeholder")) {
      const hint = getComputedStyle(el, "::placeholder").fontFamily;
      if (hint !== fu && hint !== fm) bad.push({ el: `${where(el)}::placeholder`, text: el.getAttribute("placeholder"), family: hint });
    }
  }
  return { read, bad };
}

async function main() {
  if (!fs.existsSync(path.join(out, "index.html"))) throw new Error("static export not found; run npm --prefix app/web run build first");
  const { chromium } = createRequire(path.join(repo, "tools", "poison-compare", "js", "package.json"))("playwright");
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  await browserTurn();
  try { browser = await chromium.launch({ headless: true }); }
  catch { browser = await chromium.launch({ headless: true, channel: "chrome" }); }
  // Only the states that open something of their own: "regrow" and the bar's own variants add no
  // text, and "complete" is Scenes as the flags below already leave it.
  // "late-picture" ends as the builder and the Effects page do after any click.
  const only = flag("--only");
  let rows = [...STATES.filter((s) => !["regrow", "sticky", "overflow", "long-name", "long-scene", "loading", "complete", "late-picture"].includes(s.state)), ...EXTRA];
  if (only) rows = rows.filter((r) => r.name.startsWith(only));
  const failures = [];
  let states = 0;
  let elements = 0;
  try {
    for (const size of SIZES) {
      for (const row of rows) {
        const ctx = await browser.newContext({ viewport: { width: size.w, height: size.h }, colorScheme: "dark" });
        await ctx.addInitScript((fresh) => {
          sessionStorage.setItem("canvas-rgb.launch", "font-check");
          if (fresh) return;
          localStorage.setItem("canvas-rgb.onboarding-later", "font-check");
          localStorage.setItem("canvas-rgb.chains-later", "font-check");
          localStorage.setItem("canvas-rgb.demo-onboarded", "1");
        }, row.fresh === true);
        const page = await ctx.newPage();
        const lost = [];
        page.on("response", (r) => {
          if (r.status() >= 400 && /\/_next\/static\/.*\.(js|css)$/.test(r.url())) lost.push(path.basename(r.url()));
        });
        const id = `${size.w}x${size.h} ${row.name}/${row.state ?? "extra"}`;
        try {
          await page.goto(base + row.url, { waitUntil: "load" });
          await page.evaluate(() => document.fonts.ready);
          // The exported HTML draws the shell by itself; only React's script makes it the editor.
          // global-error replaces the frame, so there is no `.app` to ask.
          if (!row.bare) await page.waitForFunction(
            () => Object.keys(document.querySelector(".app") ?? {}).some((k) => k.startsWith("__reactFiber")),
            undefined,
            { timeout: T },
          );
          await page.waitForTimeout(300);
          if (row.drive) await row.drive(page);
          else if (row.state) await driveState(page, row);
          const see = row.see ?? SEE[`${row.name}/${row.state}`];
          if (!see) throw new Error("the row names nothing its state draws");
          await page.locator(see).first().waitFor({ state: "visible", timeout: T });
          if (lost.length) throw new Error(`the page did not load ${lost.join(", ")}`);
          await page.waitForTimeout(350);
          if (shots) {
            fs.mkdirSync(shots, { recursive: true });
            await page.screenshot({ path: path.join(shots, `${row.name}-${row.state ?? "extra"}-${size.w}x${size.h}.png`) });
          }
          const m = await page.evaluate(measure);
          states += 1;
          elements += m.read;
          const seen = new Map();
          for (const b of m.bad) seen.set(`${b.el} -> ${b.family.slice(0, 60)}`, b.text);
          console.log(`${seen.size ? "FAIL" : "ok  "} ${id}  [${m.read} elements]`);
          for (const [what, text] of seen) {
            console.log(`       - ${what} "${text}"`);
            failures.push(`${id}: ${what}`);
          }
        } catch (e) {
          // A state that cannot be opened was not measured: that is a failure, never a pass.
          console.log(`FAIL ${id}: could not be driven: ${String(e).split("\n")[0].slice(0, 160)}`);
          failures.push(`${id}: not driven`);
        }
        await ctx.close();
      }
    }
  } finally {
    await browser.close();
    server.close();
  }
  console.log(`\n${states} of ${rows.length * SIZES.length} states measured, ${elements} elements, ${failures.length} failures`);
  if (failures.length || states === 0) process.exitCode = 1;
}

main().catch((e) => { console.error(e); process.exit(2); });
