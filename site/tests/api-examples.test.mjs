// The first request in the API guide: it turns the lights blue, with the body the API takes (#1133).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const site = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (file) => fs.readFileSync(path.resolve(site, file), "utf8").replace(/\r\n/g, "\n");
const page = read("content/docs/api-getting-started.md");
const BODY = '{"props":{"color":{"type":"color","value":"#0000ff"}}}';

test("the first request turns the lights blue, with the command that does the same", () => {
  const section = page.split("\n## Turn your lights blue\n")[1];
  assert.ok(section, "the page has no `Turn your lights blue` section");
  const own = section.split("\n## ")[0];
  assert.match(own, /changes every group in the active scene right away/);
  const blocks = [...own.matchAll(/```(\w+)\n([\s\S]*?)```/g)].map((m) => ({ lang: m[1], code: m[2] }));
  for (const lang of ["powershell", "sh"]) {
    const request = blocks.find((b) => b.lang === lang && b.code.includes("/api/v1/effects/solid/activate"));
    assert.ok(request, `no ${lang} request for the solid effect`);
    assert.match(request.code, /POST/i);
    assert.ok(request.code.includes(`'${BODY}'`), `the ${lang} request does not send ${BODY}`);
  }
  assert.ok(
    blocks.some((b) => b.code.includes('canvas-rgb effects activate solid --color "#0000ff"')),
    "no matching canvas-rgb command",
  );
});

test("every token read and request in the guide comes after the port check", () => {
  const check = page.indexOf("Get-NetTCPConnection -LocalPort $port");
  const token = page.indexOf("'api-token'");
  const request = page.indexOf("Invoke-RestMethod");
  assert.ok(check >= 0 && check < token && token < request, "the PowerShell check must come first");
  const shell = page.indexOf("Get-NetTCPConnection -LocalPort 9430");
  assert.ok(shell >= 0 && shell < page.indexOf('cat "$TOKEN_HOME/api-token"'), "the shell check must come first");
  assert.ok(page.indexOf("## Verify the listener") < page.indexOf("## Turn your lights blue"));
});

test("the route and the color encoding are the ones in the code", () => {
  assert.match(read("../crates/canvas-proto/src/api.rs"), /EFFECT_ACTIVATE: &str = "\/api\/v1\/effects\/\{id\}\/activate"/);
  assert.match(read("../crates/canvas-proto/src/props.rs"), /tag = "type", content = "value"/);
  assert.match(read("../crates/canvas-effects/src/solid.rs"), /\.color\("color", "Color"/);
});
