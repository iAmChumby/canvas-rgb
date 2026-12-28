import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CONFIG_TRANSFER_TIMEOUT_MS,
  DEVICE_RESCAN_TIMEOUT_MS,
  EFFECT_IMPORT_TIMEOUT_MS,
  PERIPHERAL_TIMEOUT_MS,
  LONG_WRITE_TIMEOUT_MS,
  REQUEST_TIMEOUT_MS,
  THUMBNAIL_TIMEOUT_MS,
  ZONE_RESIZE_TIMEOUT_MS,
  deadlineFor,
  dropApiConfig,
  request,
} from "@/lib/api";
import { getSnap, patchSnap, retryEffects } from "@/lib/store";
import { CMD_GET_API_CONFIG } from "@/proto/tauri";

// The deadline on a request. A request that never comes back must not leave the area pending
// for good: the frame would show a placeholder with no error and no way to try again.
//
// The deadline covers the whole request: the tray's lookup of the address, the call itself and
// the body that comes with it. A route that waits on a device gets a deadline of its own, so a
// sleeping mouse is not given up on half way through its read.

/** A fetch that never answers, and fails when the request is given up on. */
function hangingFetch() {
  return vi.fn(
    (_url: string, init?: RequestInit) =>
      new Promise((_resolve, reject) => {
        init?.signal?.addEventListener("abort", () => {
          reject(new DOMException("The operation was aborted.", "AbortError"));
        });
      }),
  );
}

/** A fetch that answers, but only after the given number of milliseconds. */
function slowFetch(ms: number) {
  return vi.fn(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms));
    return {
      ok: true,
      status: 200,
      text: async () => JSON.stringify({ ok: true }),
      json: async () => ({ ok: true }),
    } as unknown as Response;
  });
}

/** A fetch that answers with its headers, but whose body never finishes. */
function hangingBodyFetch() {
  return vi.fn(async () => {
    return {
      ok: true,
      status: 200,
      text: () => new Promise<string>(() => {}),
      json: async () => ({}),
    } as unknown as Response;
  });
}

/** A fetch that never answers, and fails when the request is given up on. It keeps the signal. */
function recordedHangingFetch(seen: { signal?: AbortSignal | null }) {
  return vi.fn(
    (_url: string, init?: RequestInit) =>
      new Promise((_resolve, reject) => {
        const signal = init?.signal ?? null;
        seen.signal = signal;
        const fail = () => reject(new DOMException("The operation was aborted.", "AbortError"));
        // A request that is handed an ended signal fails at once, as the browser does.
        if (signal?.aborted) {
          fail();
          return;
        }
        signal?.addEventListener("abort", fail);
      }),
  );
}

/** The tray: it hands out the address and the token. */
function trayThatAnswers() {
  return {
    core: {
      invoke: async (cmd: string) =>
        cmd === CMD_GET_API_CONFIG ? { base_url: "http://127.0.0.1:9430", token: "test-token" } : null,
    },
    event: { listen: async () => () => undefined },
  };
}

/** The tray: it never finishes handing out the address. */
function trayThatNeverAnswers() {
  return {
    core: {
      invoke: async (cmd: string) =>
        cmd === CMD_GET_API_CONFIG ? new Promise<never>(() => {}) : null,
    },
    event: { listen: async () => () => undefined },
  };
}

describe("the request deadline", () => {
  beforeEach(() => {
    // The tray hands the editor its address and its token.
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatAnswers();
    // The address of the last test is not the address of this one.
    dropApiConfig();
    patchSnap({ effects: null, effectsError: null, pending: [] });
  });

  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("gives up on a request that never answers", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", hangingFetch());
    const call = request("GET", "/api/v1/effects");
    const settled = expect(call).rejects.toThrow(/did not answer within/);
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    await settled;
  });

  it("does not leave the area pending when the request never answers", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", hangingFetch());
    const retry = retryEffects();
    await vi.advanceTimersByTimeAsync(10);
    // While the request is out, the frame waits: the area is pending.
    expect(getSnap().pending).toContain("effects");
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    // The deadline passed: the area is free again and the error is there to show.
    expect(getSnap().pending).not.toContain("effects");
    expect(getSnap().effectsError).toBeTruthy();
    await retry;
  });

  it("gives up on a tray that never hands out the address", async () => {
    vi.useFakeTimers();
    // The tray's own lookup never finishes: the request is waiting before it even starts.
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatNeverAnswers();
    dropApiConfig();
    const call = request("GET", "/api/v1/effects");
    const settled = expect(call).rejects.toThrow(/did not answer within/);
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    await settled;
  });

  it("asks the tray again after a lookup that hung, instead of waiting on the dead one", async () => {
    vi.useFakeTimers();
    // The tray's first lookup never finishes; the tray answers every lookup after it.
    let lookups = 0;
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {
      core: {
        invoke: async (cmd: string) => {
          if (cmd !== CMD_GET_API_CONFIG) return null;
          lookups += 1;
          if (lookups === 1) return new Promise<never>(() => {});
          return { base_url: "http://127.0.0.1:9430", token: "test-token" };
        },
      },
      event: { listen: async () => () => undefined },
    };
    dropApiConfig();
    vi.stubGlobal("fetch", slowFetch(5));

    const first = request("GET", "/api/v1/effects");
    const failed = expect(first).rejects.toThrow(/did not answer within/);
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    await failed;

    // "Try again": the tray answers now, and the request must reach it. It must not wait out
    // another ten seconds on the lookup that never finished.
    const second = request("GET", "/api/v1/effects");
    const ok = expect(second).resolves.toBeTruthy();
    await vi.advanceTimersByTimeAsync(100);
    await ok;
    expect(lookups).toBe(2);
  });

  it("keeps the answer of the lookup that is current when an abandoned lookup answers late", async () => {
    vi.useFakeTimers();
    // The tray's first lookup hangs and the deadline gives up on it. The second lookup answers
    // at once, with a token of its own. The first one answers late, with a token of its own.
    let lookups = 0;
    let releaseFirst!: (c: { base_url: string; token: string }) => void;
    const firstLookup = new Promise<{ base_url: string; token: string }>((resolve) => {
      releaseFirst = resolve;
    });
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {
      core: {
        invoke: async (cmd: string) => {
          if (cmd !== CMD_GET_API_CONFIG) return null;
          lookups += 1;
          if (lookups === 1) return firstLookup;
          return { base_url: "http://127.0.0.1:9430", token: "second-token" };
        },
      },
      event: { listen: async () => () => undefined },
    };
    dropApiConfig();

    // Every request remembers the token it was sent, so the cache is read back from them.
    const sent: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_url: string, init?: RequestInit) => {
        const headers = init?.headers as Record<string, string> | undefined;
        sent.push(headers?.Authorization ?? "");
        return {
          ok: true,
          status: 200,
          text: async () => JSON.stringify({ ok: true }),
          json: async () => ({ ok: true }),
        } as unknown as Response;
      }),
    );

    // The first request waits on the lookup that hangs, and the deadline gives up on it.
    const first = request("GET", "/api/v1/effects");
    const failed = expect(first).rejects.toThrow(/did not answer within/);
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    await failed;

    // "Try again": a new lookup, which answers at once.
    const second = request("GET", "/api/v1/effects");
    const ok = expect(second).resolves.toBeTruthy();
    await vi.advanceTimersByTimeAsync(10);
    await ok;
    expect(sent).toEqual(["Bearer second-token"]);

    // The abandoned lookup answers late. The request that was already out takes its answer,
    // but the answer is not the current one, so it must not become the cached one.
    releaseFirst({ base_url: "http://127.0.0.1:9430", token: "first-token" });
    await vi.advanceTimersByTimeAsync(10);
    expect(sent).toContain("Bearer first-token");

    // The next request reads the cache: it must find the answer of the lookup that is current.
    const third = request("GET", "/api/v1/effects");
    const okThird = expect(third).resolves.toBeTruthy();
    await vi.advanceTimersByTimeAsync(10);
    await okThird;
    expect(sent.at(-1)).toBe("Bearer second-token");
    expect(lookups).toBe(2);
  });

  it("gives up on a body that never finishes", async () => {
    vi.useFakeTimers();
    // The headers arrive, and then nothing: the body is read under the same deadline.
    vi.stubGlobal("fetch", hangingBodyFetch());
    const call = request("GET", "/api/v1/effects");
    const settled = expect(call).rejects.toThrow(/did not answer within/);
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    await settled;
  });

  it("does not give up on a zone resize at the default deadline", async () => {
    vi.useFakeTimers();
    // OpenRGB is slow to answer the resize and the enumeration after it: 12 s in all.
    vi.stubGlobal("fetch", slowFetch(12_000));
    const call = request("PATCH", "/api/v1/devices/openrgb%3A0/zones/1", { led_count: 30 });
    const settled = expect(call).resolves.toBeTruthy();
    await vi.advanceTimersByTimeAsync(12_000);
    await settled;
  });

  it("does not give up on a peripheral read at the default deadline", async () => {
    vi.useFakeTimers();
    // A sleeping mouse: the read takes 12.75 s at its worst (the adapter's own constants).
    vi.stubGlobal("fetch", slowFetch(12_000));
    const call = request("GET", "/api/v1/peripherals/x6");
    const settled = expect(call).resolves.toBeTruthy();
    await vi.advanceTimersByTimeAsync(12_000);
    await settled;
  });
});

describe("a request the caller lets go of", () => {
  // The caller may end a request it no longer needs (issue #97). That end is the caller's own
  // doing: it is not the daemon being slow, and it is not an error either.

  beforeEach(() => {
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatAnswers();
    dropApiConfig();
  });

  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("surfaces an external abort as an AbortError, not as the deadline", async () => {
    vi.useFakeTimers();
    const seen: { signal?: AbortSignal | null } = {};
    vi.stubGlobal("fetch", recordedHangingFetch(seen));
    const ctl = new AbortController();
    const call = request("GET", "/api/v1/effects", undefined, { signal: ctl.signal });
    const settled = call.then(
      () => null,
      (e: unknown) => e,
    );
    // The request is out: the tray answered and the call is on the wire.
    await vi.advanceTimersByTimeAsync(10);
    expect(seen.signal).toBeTruthy();
    // The caller does not want the answer any more, and ends the request.
    ctl.abort();
    await vi.advanceTimersByTimeAsync(10);
    const error = (await settled) as { name?: string; message?: string } | null;
    expect(error?.name).toBe("AbortError");
    // The deadline did not pass: this is not a timeout, and the daemon is not blamed.
    expect(error?.message ?? "").not.toMatch(/did not answer within/);
    // The request really was ended: the transport carries the abort.
    expect(seen.signal?.aborted).toBe(true);
  });

  it("still gives up on the deadline when the caller did not abort", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", hangingFetch());
    const ctl = new AbortController();
    const call = request("GET", "/api/v1/effects", undefined, { signal: ctl.signal });
    const settled = expect(call).rejects.toThrow(/did not answer within/);
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    await settled;
  });

  it("does not send a request the caller has already let go of", async () => {
    vi.useFakeTimers();
    const seen: { signal?: AbortSignal | null } = {};
    const fetchMock = recordedHangingFetch(seen);
    vi.stubGlobal("fetch", fetchMock);
    const ctl = new AbortController();
    ctl.abort();
    const call = request("GET", "/api/v1/effects", undefined, { signal: ctl.signal });
    const settled = call.then(
      () => null,
      (e: unknown) => e,
    );
    await vi.advanceTimersByTimeAsync(10);
    const error = (await settled) as { name?: string } | null;
    expect(error?.name).toBe("AbortError");
    // The request was never sent: the daemon was never asked.
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("surfaces an abort during the tray's lookup as an AbortError", async () => {
    vi.useFakeTimers();
    // The tray's own lookup never finishes: the request is waiting before it even starts.
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatNeverAnswers();
    dropApiConfig();
    const ctl = new AbortController();
    const call = request("GET", "/api/v1/effects", undefined, { signal: ctl.signal });
    const settled = call.then(
      () => null,
      (e: unknown) => e,
    );
    await vi.advanceTimersByTimeAsync(10);
    // The caller does not want the answer any more, and ends the request while the lookup is
    // still running.
    ctl.abort();
    await vi.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS + 50);
    const error = (await settled) as { name?: string; message?: string } | null;
    // The caller's own end is not the deadline: the lookup that hangs must not turn the caller's
    // abort into a timeout, and the daemon is not blamed for it.
    expect(error?.name).toBe("AbortError");
    expect(error?.message ?? "").not.toMatch(/did not answer within/);
  });
});

describe("the deadlines of the routes", () => {
  it("pins the default deadline", () => {
    expect(REQUEST_TIMEOUT_MS).toBe(10_000);
  });

  it("pins the deadline of every route that waits on a device", () => {
    expect(PERIPHERAL_TIMEOUT_MS).toBe(30_000);
    expect(EFFECT_IMPORT_TIMEOUT_MS).toBe(60_000);
    expect(THUMBNAIL_TIMEOUT_MS).toBe(65_000);
    expect(CONFIG_TRANSFER_TIMEOUT_MS).toBe(60_000);
    expect(DEVICE_RESCAN_TIMEOUT_MS).toBe(30_000);
    // 4 stalled replies x 5 s (OpenRGB's REPLY_TIMEOUT) = 20 s, and half again as margin.
    expect(ZONE_RESIZE_TIMEOUT_MS).toBe(30_000);
    // Fan writes: the daemon's own worst case is about 20 s (see api.ts).
    // The long writes (a fan profile save, a chain setup, a chain commit) sit a little above
    // the daemon's own per-request bound of 60 s, so the daemon always answers first.
    expect(LONG_WRITE_TIMEOUT_MS).toBe(70_000);
  });

  it("gives the slow routes their own deadline and the rest the short one", () => {
    expect(deadlineFor("/api/v1/peripherals")).toBe(PERIPHERAL_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/peripherals/x6")).toBe(PERIPHERAL_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/peripherals/x6/access")).toBe(PERIPHERAL_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/effects/import")).toBe(EFFECT_IMPORT_TIMEOUT_MS);
    // The check loads the file as the import does (#1182).
    expect(deadlineFor("/api/v1/effects/inspect")).toBe(EFFECT_IMPORT_TIMEOUT_MS);
    // The thumbnail: one render inside the renderer's budget plus the queue ahead of it.
    expect(deadlineFor("/api/v1/effects/wet%20smear/thumbnail")).toBe(THUMBNAIL_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/config/export")).toBe(CONFIG_TRANSFER_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/config/import")).toBe(CONFIG_TRANSFER_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/devices?rescan=1")).toBe(DEVICE_RESCAN_TIMEOUT_MS);
    // The resize of a zone waits on OpenRGB while it holds the adapter: it has its own deadline.
    expect(deadlineFor("/api/v1/devices/openrgb%3A0/zones/2")).toBe(ZONE_RESIZE_TIMEOUT_MS);
    // Every fan write may wait behind a long one (A-077).
    expect(deadlineFor("/api/v1/fans/headers/cpu_fan")).toBe(LONG_WRITE_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/fans/hot")).toBe(LONG_WRITE_TIMEOUT_MS);
    // A fan profile save is the long one: several exchanges in a row, each bounded at 5 s, so
    // its deadline sits above the daemon's own 60 s bound and the daemon answers first.
    expect(deadlineFor("/api/v1/fans/profiles/quiet")).toBe(LONG_WRITE_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/fans/profiles/quiet?expected_rev=2")).toBe(LONG_WRITE_TIMEOUT_MS);
    // A chain setup and its commit are the long chain writes; the list and the light heartbeat
    // keep the short default.
    expect(deadlineFor("/api/v1/chains")).toBe(REQUEST_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/chains/dev/zones/0/setup")).toBe(LONG_WRITE_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/chains/dev/zones/0/setup/commit")).toBe(LONG_WRITE_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/chains/dev/zones/0/setup/empty")).toBe(LONG_WRITE_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/chains/dev/zones/0/setup/light")).toBe(REQUEST_TIMEOUT_MS);
    // The fans status poll answers from the daemon's cache and stays short.
    expect(deadlineFor("/api/v1/fans")).toBe(REQUEST_TIMEOUT_MS);
    // Everything else is short: the daemon answers in well under a second.
    // The delete of a display waits for one pass of the display task (about 1.6 s): the short
    // deadline covers it, and a longer one would be a claim nothing supports.
    expect(deadlineFor("/api/v1/displays/chione")).toBe(REQUEST_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/status")).toBe(REQUEST_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/effects")).toBe(REQUEST_TIMEOUT_MS);
    expect(deadlineFor("/api/v1/devices")).toBe(REQUEST_TIMEOUT_MS);
  });
});

describe("the demo backend and a request the caller lets go of", () => {
  // The demo answers from memory: there is no request to let go of, and the answer is dropped
  // anyway. A caller that has already let go of the request still gets the same answer it gets
  // on a real daemon: an abort is not an error, and it is not the deadline either (issue #97).

  beforeEach(() => {
    // No Tauri host: the app runs on the demo backend.
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
  });

  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("surfaces an already-aborted signal as an AbortError", async () => {
    const ctl = new AbortController();
    ctl.abort();
    const call = request("GET", "/api/v1/effects", undefined, { signal: ctl.signal });
    const settled = call.then(
      () => null,
      (e: unknown) => e,
    );
    const error = (await settled) as { name?: string } | null;
    expect(error?.name).toBe("AbortError");
  });
});

describe("a 413 answer with no JSON message", () => {
  beforeEach(() => {
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatAnswers();
    dropApiConfig();
  });

  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
    vi.unstubAllGlobals();
  });

  it("explains that the file is too large instead of saying HTTP 413", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({
        ok: false,
        status: 413,
        headers: new Headers(),
        json: async () => {
          throw new SyntaxError("Unexpected token F in JSON");
        },
      }) as unknown as Response),
    );
    const error = await request("POST", "/api/v1/config/import", {}).then(
      () => null,
      (e: unknown) => e as { status?: number; message?: string },
    );
    expect(error?.status).toBe(413);
    expect(error?.message).not.toBe("HTTP 413");
    expect(error?.message).toMatch(/too large/i);
  });
});

describe("requests while the background service is not answering (#928)", () => {
  beforeEach(() => {
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = trayThatAnswers();
    dropApiConfig();
  });

  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
    dropApiConfig();
    vi.unstubAllGlobals();
  });

  it("sends every request out: no local hold stands between a kept page and the service", async () => {
    const seen: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        seen.push(url);
        return {
          ok: true,
          status: 200,
          text: async () => JSON.stringify({ ok: true }),
          json: async () => ({ ok: true }),
          headers: new Headers(),
        } as unknown as Response;
      }),
    );

    // A kept page's own polling, heartbeat and save all really leave: while the service is down
    // they fail the way any unanswered request does, and the page shows its normal message.
    await expect(request("GET", "/api/v1/effects")).resolves.toEqual({ ok: true });
    await expect(request("POST", "/api/v1/effects/draft", {})).resolves.toEqual({ ok: true });
    await expect(request("GET", "/api/v1/status")).resolves.toEqual({ ok: true });
    expect(seen).toEqual([
      "http://127.0.0.1:9430/api/v1/effects",
      "http://127.0.0.1:9430/api/v1/effects/draft",
      "http://127.0.0.1:9430/api/v1/status",
    ]);
  });
});
