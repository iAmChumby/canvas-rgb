// The site's copy helper (#926): the Clipboard API, the execCommand fallback's real boolean
// answer, and a 404 from a docs Markdown fetch never reported as copied.

import test from "node:test";
import assert from "node:assert/strict";
import { copyText, fetchMarkdown } from "../src/lib/clipboard.mjs";

function withGlobals({ clipboard, execCommand }, run) {
  const hadNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const hadDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  const body = { children: [], appendChild(node) { this.children.push(node); }, removeChild(node) {
    this.children = this.children.filter((c) => c !== node);
  } };
  const document = {
    body,
    createElement() {
      return { value: "", style: {}, setAttribute() {}, select() { this.selected = true; } };
    },
    execCommand,
  };
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard } });
  Object.defineProperty(globalThis, "document", { configurable: true, value: document });
  return Promise.resolve()
    .then(() => run({ body }))
    .finally(() => {
      if (hadNavigator) Object.defineProperty(globalThis, "navigator", hadNavigator);
      else delete globalThis.navigator;
      if (hadDocument) Object.defineProperty(globalThis, "document", hadDocument);
      else delete globalThis.document;
    });
}

test("the Clipboard API success reports copied", async () => {
  let written = null;
  await withGlobals(
    { clipboard: { writeText: async (text) => { written = text; } }, execCommand: () => false },
    async () => {
      assert.equal(await copyText("hello"), true);
      assert.equal(written, "hello");
    },
  );
});

test("the execCommand fallback reports success only when it returns true", async () => {
  await withGlobals(
    { clipboard: { writeText: async () => { throw new Error("denied"); } }, execCommand: () => true },
    async ({ body }) => {
      assert.equal(await copyText("hello"), true);
      assert.equal(body.children.length, 0, "the temp textarea is removed");
    },
  );
});

test("a refused fallback reports failure and removes the temp textarea", async () => {
  await withGlobals(
    { clipboard: { writeText: async () => { throw new Error("denied"); } }, execCommand: () => false },
    async ({ body }) => {
      assert.equal(await copyText("hello"), false);
      assert.equal(body.children.length, 0);
    },
  );
  await withGlobals(
    { clipboard: { writeText: async () => { throw new Error("denied"); } }, execCommand: () => { throw new Error("no"); } },
    async ({ body }) => {
      assert.equal(await copyText("hello"), false);
      assert.equal(body.children.length, 0);
    },
  );
});

test("a docs Markdown fetch returns its body when ok and refuses 404 or a network error", async () => {
  const ok = async () => ({ ok: true, status: 200, text: async () => "# Page" });
  assert.equal(await fetchMarkdown("/docs.md", ok), "# Page");
  const notFound = async () => ({ ok: false, status: 404, text: async () => "not found" });
  await assert.rejects(() => fetchMarkdown("/docs.md", notFound), /404/);
  const offline = async () => { throw new Error("offline"); };
  await assert.rejects(() => fetchMarkdown("/docs.md", offline), /offline/);
});
