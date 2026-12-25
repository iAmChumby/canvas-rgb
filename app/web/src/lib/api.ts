// HTTP client for the daemon's loopback API (crates/canvas-proto/src/api.rs).
// Every request carries `Authorization: Bearer <token>` (G9); the token is read at runtime
// from the Tauri host and never enters the bundle. In a plain browser the call goes to the
// demo backend instead (see demo.ts), with the same paths and the same error shapes.

import type { ApiConfig } from "@/proto/ApiConfig";
import type { ApiError } from "@/proto/ApiError";
import { fetchApiConfig, isDemo } from "@/lib/host";
import { demoRequest } from "@/lib/demo";
import { ApiFailure, messageOf } from "@/lib/errors";
import { routes } from "@/proto/routes";

export { ApiFailure, hintOf, isScrubbedMessage, isUnreachable, messageOf } from "@/lib/errors";

let cachedConfig: ApiConfig | null = null;
let pendingConfig: Promise<ApiConfig> | null = null;

/**
 * The address and token the tray hands out. Every fetch re-runs the tray's check that the 9430
 * listener is canvas-rgbd.exe under this user, so the cache lives only while requests succeed:
 * `dropApiConfig` clears it on a network failure and on a 401, and the next request asks the
 * tray again. Requests that start together share one lookup.
 */
export async function apiConfig(): Promise<ApiConfig> {
  if (cachedConfig) return cachedConfig;
  if (!pendingConfig) {
    const lookup: Promise<ApiConfig> = fetchApiConfig().then((c) => {
      if (pendingConfig === lookup) cachedConfig = c;
      return c;
    });
    pendingConfig = lookup;
    const clear = () => {
      if (pendingConfig === lookup) pendingConfig = null;
    };
    lookup.then(clear, clear);
  }
  return pendingConfig as Promise<ApiConfig>;
}

/**
 * Lets go of a lookup that is still running. A lookup that hangs would otherwise be shared by
 * every later request, and each of them would wait out its deadline on the same dead promise.
 * The next request asks the tray again. A lookup that finishes late is dropped too: only the
 * lookup that is current may fill the cache.
 */
function abandonPendingConfig(): void {
  pendingConfig = null;
}

/** Forgets the token. The next request fetches it again, which runs the tray's peer check again. */
export function dropApiConfig(): void {
  cachedConfig = null;
  pendingConfig = null;
}

export type Method = "GET" | "PUT" | "PATCH" | "POST" | "DELETE";

/**
 * What a caller may say about a request of its own.
 *
 * `signal` ends the request when the caller no longer wants the answer (issue #97). That end
 * is the caller's own doing: it is not the deadline, and it is not the daemon being slow, so it
 * surfaces as an `AbortError` and not as a timeout.
 */
export type RequestOptions = { signal?: AbortSignal };

/**
 * The deadline of a request that answers in a moment. A request that never answers would
 * leave the area pending for good: no error, no button, and nothing to try again. The daemon
 * answers in well under a second, so this is only the ceiling for a daemon that has stopped
 * mid-call.
 */
export const REQUEST_TIMEOUT_MS = 10_000;

/**
 * The deadline of the peripherals: the routes that open a device and read it.
 *
 * The read of a peripheral is the slow one: the mouse may be asleep, and the adapter then
 * makes two passes over its five reports with a wait for the mouse to wake in between. The
 * worst case comes from the adapter's own constants
 * (`crates/canvas-adapters/src/attack_shark_x6/mod.rs`, next to `Pace`):
 *
 * - one pass, every report refused: 5 reports x 2 attempts (`GRANT_ATTEMPTS`) x 250 ms
 *   (`grant_wait`) = 2.5 s, plus the pause between the reports, 4 x 500 ms (`report_pause`)
 *   = 2.0 s -> 4.5 s;
 * - the wait for the mouse to wake: up to 5 s (`wake_wait`);
 * - a second pass, the mouse awake and the grant given at once: 5 x 250 ms = 1.25 s, plus
 *   4 x 500 ms = 2.0 s -> 3.25 s.
 *
 * 4.5 s + 5 s + 3.25 s = 12.75 s. The route also enumerates the USB bus and opens the device
 * before it reads it, so the deadline is twice the worst case: 30 s.
 */
export const PERIPHERAL_TIMEOUT_MS = 30_000;

/**
 * The deadline of the effect import: the file is parsed (the effect's script runs), written
 * and the whole effects folder is parsed again. A library of effects takes a while.
 */
export const EFFECT_IMPORT_TIMEOUT_MS = 60_000;

/**
 * The deadline of a draft preview: the daemon parses the draft and renders its 24-frame loop on
 * a blocking thread with the renderer's own 30 s budget (`RENDER_BUDGET`,
 * `crates/canvas-daemon/src/thumbnail.rs`). A draft whose script never returns is stopped at
 * that budget; the request then still answers, so the deadline only gives up on a daemon that
 * stopped mid-render. Five seconds of margin cover handing the answer back.
 */
export const EFFECT_PREVIEW_TIMEOUT_MS = 35_000;

/**
 * The deadline of an effect thumbnail, from the moment it is sent: the daemon renders the tile
 * headless inside the renderer's own 30 s budget (`RENDER_BUDGET`,
 * `crates/canvas-daemon/src/thumbnail.rs`), two at a time (`CONCURRENT_RENDERS`). The editor
 * sends at most two at once (`THUMBS_IN_FLIGHT`, `lib/thumbs.ts`) and the rest wait on its side,
 * so a sent request waits for at most one render ahead of it on a daemon shared with another
 * window, plus its own render and five seconds of margin: the same shape as the draft preview's
 * deadline above. A daemon that hangs instead of answering costs this long per pair of tiles.
 */
export const THUMBNAIL_TIMEOUT_MS = 65_000;

/**
 * The deadline of the config export and import: the whole configuration moves, and the export
 * asks the fan service over the pipe before it answers.
 */
export const CONFIG_TRANSFER_TIMEOUT_MS = 60_000;

/**
 * The deadline of the device rescan (`GET /devices?rescan=1`): the daemon reads OpenRGB's device
 * list again, or connects to OpenRGB first when the link is down. It asks OpenRGB to look at the
 * hardware again, then re-reads what OpenRGB reports.
 * The daemon answers within its own budgets: OpenRGB's detection settling (15 s at most,
 * `RescanTiming::cap` in `crates/canvas-adapters/src/openrgb.rs`; a detection still running then
 * is answered with the list the daemon holds, and its list is applied when it settles) plus `RESCAN_BUDGET` +
 * `RESCAN_QUEUE_WAIT` (10 s, `crates/canvas-daemon/src/openrgb_supervisor.rs`), 25 s; the other
 * 5 s of the 30 s are margin.
 */
export const DEVICE_RESCAN_TIMEOUT_MS = 30_000;

/**
 * The deadline of the resize of a zone (`PATCH /devices/{id}/zones/{zone}`): the daemon takes
 * the OpenRGB adapter's lock and waits on OpenRGB's replies while it holds it. The handler
 * (`crates/canvas-daemon/src/api/devices.rs`) stops at its first failed request, so a stuck
 * OpenRGB costs one reply timeout, not one per request. The constant is `REPLY_TIMEOUT`,
 * 5 s (`crates/canvas-adapters/src/openrgb.rs`). The handler takes the lock twice, and each
 * time it can wait out one stalled reply of whoever holds it, then waits on its own:
 *
 * - lock 1, held by a call that is stalled on a reply: 5 s;
 * - `set_zone_size` (the resize, then an enumeration of the controllers), one stalled
 *   reply: 5 s;
 * - lock 2, held by a call that is stalled on a reply: 5 s;
 * - `discover` (an enumeration again), one stalled reply: 5 s.
 *
 * 4 x 5 s = 20 s. A resize that landed must not be reported as a timeout, so the deadline
 * adds half again as margin: 30 s. The deadline is six reply timeouts long (30 s = 6 x
 * `REPLY_TIMEOUT`): four of them are the stalls above, and two of them are the margin.
 *
 * What the 30 s covers is the handler's own requests, with one stall per stage. What it does
 * not cover is another holder of the same lock: the supervisor's reconnect
 * (`crates/canvas-daemon/src/openrgb_supervisor.rs`, `connect_and_prepare`) takes the lock for
 * its TCP connect (no timeout of its own, `openrgb.rs`, `connect`), the handshake, an
 * enumeration of the controllers, the re-apply of every saved zone (each one enumerates them
 * again) and, when any zone is saved, one more enumeration. An enumeration is one request plus
 * one per controller, and each request can wait `REPLY_TIMEOUT`, so on a slow OpenRGB that
 * reconnect can hold the lock past 30 s. A resize that waits for such a reconnect is given up
 * on by the editor, and the daemon may still carry it out.
 */
export const ZONE_RESIZE_TIMEOUT_MS = 30_000;

/**
 * The deadline of a fan write (everything under `/fans` except the status poll): the daemon
 * waits on the fan service over the pipe, one exchange bounded at 5 s
 * (`FANS_LOCK_PIPE_LIMIT`, `crates/canvas-daemon/src/state.rs`). A write of one header or the
 * hot limits is one such exchange; a profile save is several in a row and takes the long
 * deadline instead (see LONG_WRITE_TIMEOUT_MS). 30 s covers the one-exchange writes with wide
 * margin. A write reported as timed out while the daemon is still carrying it out would leave
 * the editor saying "not saved" over a write that lands (A-077). The status poll itself
 * (`GET /fans`) answers from the daemon's cache and keeps the short default.
 */
export const FAN_WRITE_TIMEOUT_MS = 30_000;

/**
 * The deadline of the long writes that change something and may run for most of the daemon's
 * own per-request bound: a fan profile save (several service exchanges in a row, each bounded
 * at 5 s, with a read-back and a push, and one more read-back when only the push's answer was
 * lost), a chain setup (the header is raised and the devices re-read), and a chain commit (a
 * resize plus a re-read of the devices, several OpenRGB replies in a row at 5 s each,
 * `REPLY_TIMEOUT` in `crates/canvas-adapters/src/openrgb.rs`). The daemon stops a handler at
 * `REQUEST_TIMEOUT` (60 s, `crates/canvas-daemon/src/api/bounds.rs`), so the editor's deadline
 * sits a little above that bound and the daemon always answers first: a write the daemon is
 * still carrying out is never reported as timed out here while it later lands (A-077). The
 * chain reads, the list and the setup light heartbeat keep the short default, and the other
 * fan writes keep FAN_WRITE_TIMEOUT_MS.
 */
export const LONG_WRITE_TIMEOUT_MS = 70_000;

/**
 * The deadline of one route. The default is short; the routes that wait on a device, or that
 * move a lot of work, get the time their worst case needs. The route is matched on its path,
 * so a request to the same route always gets the same deadline.
 *
 * Every route that awaits an adapter has a line here or a reason it keeps the default:
 *
 * - the peripherals, the zone resize, the effect import, the config transfer, the effect
 *   thumbnail, the rescan, the fan writes, the fan profile saves and the chain setup and
 *   commit have named deadlines above;
 * - `DELETE /displays/{id}` waits for the lock of the display adapter, which the display task
 *   holds for one pass. A pass is one connect (CHIONE: 500 ms `QUERY_WAIT` + up to 1000 ms
 *   `QUERY_REPLY_TIMEOUT_MS` = 1.5 s, `crates/canvas-adapters/src/chione.rs`) and then one
 *   write and ack read per display (`ACK_TIMEOUT_MS`, 100 ms each); its own disconnect is
 *   immediate. About 1.6 s for the one display the machine has, so the default 10 s covers it;
 * - `GET /diag/readback` waits on OpenRGB for each device, but the editor never calls it.
 *
 * The other routes answer from memory or from a file and wait on no device.
 */
export function deadlineFor(path: string): number {
  // The peripherals: the enumeration opens the USB devices, and the read of one waits for a
  // sleeping mouse to wake.
  if (path.startsWith(routes.peripherals)) return PERIPHERAL_TIMEOUT_MS;
  // The effect import: the file is parsed, written and the folder is parsed again.
  if (path.startsWith(routes.effectsImport)) return EFFECT_IMPORT_TIMEOUT_MS;
  // The draft preview: one render of the loop, inside the renderer's 30 s budget.
  if (path === routes.effectPreview) return EFFECT_PREVIEW_TIMEOUT_MS;
  // The effect thumbnail: one render inside the renderer's budget, plus the queue ahead of it.
  if (path.startsWith(routes.effects) && path.endsWith("/thumbnail")) return THUMBNAIL_TIMEOUT_MS;
  // The config export and import: the whole configuration moves.
  if (path.startsWith(routes.configExport) || path.startsWith(routes.configImport)) {
    return CONFIG_TRANSFER_TIMEOUT_MS;
  }
  // The zone resize: the daemon waits on OpenRGB while it holds the adapter.
  if (path.startsWith(routes.devices) && path.includes("/zones/")) return ZONE_RESIZE_TIMEOUT_MS;
  // The rescan: the daemon asks OpenRGB for its devices again, and may connect first.
  if (path.startsWith(routes.devices) && path.includes("rescan")) return DEVICE_RESCAN_TIMEOUT_MS;
  // A fan profile save: the long fan write, above the daemon's own bound (see
  // LONG_WRITE_TIMEOUT_MS). The profile routes carry the name after `/profiles/`.
  if (path.startsWith(`${routes.fans}/profiles/`)) return LONG_WRITE_TIMEOUT_MS;
  // A fan write: the daemon waits on the fan service over the pipe, several exchanges in a row
  // (see FAN_WRITE_TIMEOUT_MS). The status poll is the exact path and keeps the short default:
  // it answers from the daemon's cache.
  if (path.startsWith(`${routes.fans}/`)) return FAN_WRITE_TIMEOUT_MS;
  // A chain setup and its commit: the long chain writes (see LONG_WRITE_TIMEOUT_MS). The
  // chains routes are spelled in endpoints.ts, as routes.ts does not carry them yet; the list,
  // the light heartbeat and the rest keep the short default.
  if (
    path.startsWith("/api/v1/chains") &&
    (path.endsWith("/setup") || path.endsWith("/setup/commit"))
  ) {
    return LONG_WRITE_TIMEOUT_MS;
  }
  return REQUEST_TIMEOUT_MS;
}

/**
 * Sends one request to the daemon and returns the body it read, or throws ApiFailure.
 *
 * The deadline covers the whole request: the tray's lookup of the address and the token, the
 * call itself, and the body that comes with it. A request that hangs anywhere in that chain
 * is given up on, so the area is never left pending with no error and no way to try again.
 *
 * The caller may also end the request itself (`opts.signal`): it does not want the answer any
 * more, and the daemon should stop working on it.
 */
async function send<T>(
  method: Method,
  path: string,
  body: unknown | undefined,
  read: (res: Response) => Promise<T>,
  opts?: RequestOptions,
): Promise<T> {
  const external = opts?.signal;
  // A request the caller has already let go of is not sent at all.
  if (external?.aborted) throw aborted();

  const budget = deadlineFor(path);
  const controller = new AbortController();
  // The caller's own end reaches the request as well, so the daemon stops working on it.
  const onExternalAbort = () => controller.abort();
  external?.addEventListener("abort", onExternalAbort);
  // The deadline: it ends the request, and it is what the frame says when it passes.
  let stopTimer: () => void = () => {};
  const deadline = new Promise<never>((_resolve, reject) => {
    const timer = setTimeout(() => {
      // If the deadline passed during the tray's lookup, that lookup is dead for every request
      // after this one too: the next request asks the tray again.
      abandonPendingConfig();
      controller.abort();
      reject(
        new ApiFailure(
          0,
          "timeout",
          `canvas-rgb did not answer within ${Math.round(budget / 1000)} seconds. It may be stopped, or busy.`,
        ),
      );
    }, budget);
    stopTimer = () => clearTimeout(timer);
  });

  try {
    const work = (async () => {
      let config: ApiConfig;
      try {
        // The tray's lookup is raced against the caller's own end: a lookup that hangs must not
        // turn the caller's abort into the deadline's timeout, and the daemon is not blamed for an
        // answer the caller did not want (issue #97).
        config = await racedAgainstAbort(apiConfig(), external);
      } catch (e) {
        if (external?.aborted) {
          // The caller let go of this request: it is not an error, and the tray is not blamed.
          throw aborted();
        }
        throw new ApiFailure(0, "unreachable", `The tray app did not provide the API address: ${messageOf(e)}`);
      }

      const headers: Record<string, string> = { Authorization: `Bearer ${config.token}` };
      if (body !== undefined) headers["Content-Type"] = "application/json";

      let res: Response;
      try {
        res = await fetch(config.base_url + path, {
          method,
          headers,
          body: body === undefined ? undefined : JSON.stringify(body),
          cache: "no-store",
          signal: controller.signal,
        });
      } catch {
        if (external?.aborted) {
          // The caller let go of this request: it is not an error, and the deadline did not pass.
          throw aborted();
        }
        if (controller.signal.aborted) {
          // The deadline passed. The daemon may be busy or gone: either way the editor waits no
          // longer for this answer.
          throw new ApiFailure(
            0,
            "timeout",
            `canvas-rgb did not answer within ${Math.round(budget / 1000)} seconds. It may be stopped, or busy.`,
          );
        }
        // The listener may be gone, or another process may be about to take its place: the token is
        // not trusted again until the tray has checked the listener once more.
        dropApiConfig();
        // A cross-origin request that fails like this is either a service that is down or a reply the
        // browser was not allowed to read. Say so, instead of blaming the network.
        throw new ApiFailure(
          0,
          "unreachable",
          "canvas-rgb did not answer. It may be stopped, or the browser was not allowed to read its reply.",
        );
      }

      if (res.status === 401) dropApiConfig(); // the token changed (a purge and reinstall): ask again

      if (!res.ok) {
        let parsed: Partial<ApiError> = {};
        try {
          parsed = (await res.json()) as Partial<ApiError>;
        } catch {
          parsed = {};
        }
        const code = typeof parsed.error === "string" ? parsed.error : "http";
        const message =
          typeof parsed.message === "string" && parsed.message.length > 0
            ? parsed.message
            : res.status === 413
              ? "This file is too large for canvas-rgb to read."
              : `HTTP ${res.status}`;
        // The preview route says how long to wait while both render slots are busy. Seconds
        // in the header; milliseconds everywhere in the editor.
        const retry = Number(res.headers.get("retry-after"));
        const retryAfterMs = Number.isFinite(retry) && retry > 0 ? retry * 1000 : undefined;
        const hint = typeof parsed.hint === "string" && parsed.hint.length > 0 ? parsed.hint : undefined;
        // The whole body goes with the failure: a stale write's 409 carries the document as
        // it is now (#473), and `staleWriteOf` hands it back to the editor.
        throw new ApiFailure(res.status, code, message, retryAfterMs, hint, parsed);
      }
      // The body is read under the same deadline: a body that never finishes is a timeout too.
      return await read(res);
    })();
    return await Promise.race([work, deadline]);
  } finally {
    stopTimer();
    external?.removeEventListener("abort", onExternalAbort);
  }
}

/** The error a request that was let go of carries: an abort, and not a failure. */
function aborted(): DOMException {
  return new DOMException("The request was aborted.", "AbortError");
}

/**
 * Waits for work that the caller may end at any time.
 *
 * The caller's end is its own doing: it is not the deadline, and it is not the daemon being slow,
 * so it surfaces as an `AbortError` and not as a timeout (issue #97). Work that is already running
 * is left to finish on its own: the tray's lookup cannot be called back, and the daemon stops
 * working on a request when the request's signal ends.
 */
function racedAgainstAbort<T>(work: Promise<T>, signal: AbortSignal | undefined): Promise<T> {
  if (!signal) return work;
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(aborted());
    if (signal.aborted) {
      reject(aborted());
      return;
    }
    signal.addEventListener("abort", onAbort, { once: true });
    work.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (error: unknown) => {
        signal.removeEventListener("abort", onAbort);
        reject(error);
      },
    );
  });
}

/** Told of every write the daemon accepted. Scenes uses it to say when a save will apply (#577). */
export const writeListeners = new Set<(method: Method, path: string) => void>();

export async function request<T>(
  method: Method,
  path: string,
  body?: unknown,
  opts?: RequestOptions,
): Promise<T> {
  if (isDemo()) {
    // A request the caller has already let go of is not made at all. The demo backend answers
    // from memory and there is no request to let go of, but the caller's end is its own doing,
    // and it surfaces as an `AbortError` on the demo backend as well (issue #97).
    if (opts?.signal?.aborted) throw aborted();
    // The demo backend answers from memory: there is no request to let go of, and the signal is
    // ignored there. The caller drops the answer anyway.
    return (await demoRequest(method, path, body)) as T;
  }
  const answer = await send<T>(
    method,
    path,
    body,
    async (res) => {
      if (res.status === 204) return undefined as T;
      const text = await res.text();
      if (text.length === 0) return undefined as T;
      return JSON.parse(text) as T;
    },
    opts,
  );
  if (method !== "GET") for (const heard of writeListeners) heard(method, path);
  return answer;
}

/** A GET whose answer is binary (the effect thumbnails). */
export async function requestBinary(path: string): Promise<ArrayBuffer> {
  if (isDemo()) {
    return (await demoRequest("GET", path, undefined)) as ArrayBuffer;
  }
  return send("GET", path, undefined, (res) => res.arrayBuffer());
}
