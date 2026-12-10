import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dropApiConfig } from "@/lib/api";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { CONFLICT_MESSAGE, removedMessage, staleWriteOf, writeQuery } from "@/lib/staleWrite";
import { INITIAL_SETTINGS } from "@/lib/fixtures";
import { CMD_GET_API_CONFIG } from "@/proto/tauri";
import type { Settings } from "@/proto/Settings";
import type { Stack } from "@/proto/Stack";

// #473: a stale write is a 409 whose `error` is "stale", and only that. The other 409s (a name
// taken, in use, busy) keep "conflict", so one helper tells them apart by the code. A save names
// the revision it was read at on the query, and the daemon's answer keeps the document a stale
// write carries so the editor can show it.

function ok(body: unknown): Response {
  return {
    ok: true,
    status: 200,
    headers: new Headers(),
    text: async () => JSON.stringify(body),
    json: async () => body,
  } as unknown as Response;
}

function refused(status: number, body: unknown): Response {
  return {
    ok: false,
    status,
    headers: new Headers(),
    text: async () => JSON.stringify(body),
    json: async () => body,
  } as unknown as Response;
}

function trayThatAnswers() {
  return {
    core: {
      invoke: async (cmd: string) =>
        cmd === CMD_GET_API_CONFIG ? { base_url: "http://127.0.0.1:9430", token: "test-token" } : null,
    },
    event: { listen: async () => () => undefined },
  };
}

describe("the words a stale write carries", () => {
  it("pins the sentence the pages say, and the removed one", () => {
    expect(CONFLICT_MESSAGE).toBe("Changed in another window");
    expect(removedMessage("fan profile")).toBe("That fan profile was removed in another window");
  });

  it("names the revision on the query, and names none when there is none", () => {
    expect(writeQuery("/api/v1/settings", 4)).toBe("/api/v1/settings?expected_rev=4");
    // A brand-new document, or one this window never saved, checks nothing.
    expect(writeQuery("/api/v1/settings", undefined)).toBe("/api/v1/settings");
    // Revision 0 is a document saved before revisions existed: it is a revision, not "none".
    expect(writeQuery("/api/v1/stacks/x", 0)).toBe("/api/v1/stacks/x?expected_rev=0");
  });
});

describe("telling a stale write from every other failure", () => {
  it("is a stale write only when the status is 409 and the code is stale", () => {
    const body = { error: "stale", message: "changed", current: { rev: 7 } };
    expect(staleWriteOf(new ApiFailure(409, "stale", "changed", undefined, undefined, body))).toEqual(body);
    // The other 409s keep their own code and read as what they are.
    expect(staleWriteOf(new ApiFailure(409, "conflict", "Sunset glow is already a stack's name"))).toBeNull();
    expect(staleWriteOf(new ApiFailure(409, "in_use", "the pattern is played by a scene"))).toBeNull();
    expect(staleWriteOf(new ApiFailure(500, "stale", "not a 409"))).toBeNull();
    expect(staleWriteOf(new Error("stale"))).toBeNull();
  });

  it("answers current: null when the document was removed", () => {
    const e = new ApiFailure(409, "stale", "removed", undefined, undefined, {
      error: "stale",
      message: "removed",
      current: null,
    });
    expect(staleWriteOf(e)?.current).toBeNull();
  });
});

describe("the writes name the revision on the wire", () => {
  beforeEach(() => {
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatAnswers();
    dropApiConfig();
  });

  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
    vi.unstubAllGlobals();
  });

  it("puts expected_rev on a stack, a pattern, a fan profile and the settings", async () => {
    const urls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        urls.push(url);
        return ok({});
      }),
    );
    const stack: Stack = { id: "stack:Sunset glow", layers: [] };
    const settings: Settings = { ...INITIAL_SETTINGS };

    await api.putStack("stack:Sunset glow", stack, 7);
    await api.putPattern("pattern:Intake", { id: "pattern:Intake", built_on: { led_count: 1, arrangement: "single" }, frames: [], motion: { type: "none" } }, 4);
    await api.putFanProfile("Quiet", { name: "Quiet", headers: {} }, 2);
    await api.putSettings(settings, 9);

    expect(urls).toEqual([
      "http://127.0.0.1:9430/api/v1/stacks/stack%3ASunset%20glow?expected_rev=7",
      "http://127.0.0.1:9430/api/v1/patterns/pattern%3AIntake?expected_rev=4",
      "http://127.0.0.1:9430/api/v1/fans/profiles/Quiet?expected_rev=2",
      "http://127.0.0.1:9430/api/v1/settings?expected_rev=9",
    ]);
  });

  it("sends no query when the rev is unknown", async () => {
    const urls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        urls.push(url);
        return ok({});
      }),
    );
    await api.putStack("stack:New", { id: "stack:New", layers: [] });
    expect(urls).toEqual(["http://127.0.0.1:9430/api/v1/stacks/stack%3ANew"]);
  });

  it("keeps the document a stale 409 answers with", async () => {
    const current: Stack = { id: "stack:Sunset glow", rev: 12, layers: [] };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => refused(409, { error: "stale", message: "it changed", current })),
    );
    const e = await api.putStack("stack:Sunset glow", { id: "stack:Sunset glow", layers: [] }, 3).catch((err) => err);
    expect(e).toBeInstanceOf(ApiFailure);
    expect((e as ApiFailure).code).toBe("stale");
    expect(staleWriteOf<Stack>(e)?.current).toEqual(current);
  });
});
