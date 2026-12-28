import { describe, expect, it } from "vitest";
import { demoRequest } from "@/lib/demo";
import type { SafeStartAnswer } from "@/proto/SafeStartAnswer";

// Fails if any page load or button reachable in the no-hardware example (`demo.ts`) returns
// "no route" (#1169).

const NO_ROUTE = /no route/i;

async function call(method: "GET" | "PUT" | "PATCH" | "POST" | "DELETE", path: string, body?: unknown) {
  try {
    return await demoRequest(method, path, body);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (NO_ROUTE.test(message)) {
      throw new Error(`${method} ${path} has no handler in demo.ts: ${message}`);
    }
    throw error;
  }
}

describe("demo.ts route coverage (#1169)", () => {
  it("answers every page GET route without returning no route", async () => {
    for (const path of [
      "/api/v1/status",
      "/api/v1/output",
      "/api/v1/devices",
      "/api/v1/white-balance",
      "/api/v1/effects",
      "/api/v1/effects/draft",
      "/api/v1/peripherals",
      "/api/v1/stacks",
      "/api/v1/patterns",
      "/api/v1/scenes",
      "/api/v1/lights",
      "/api/v1/chains",
      "/api/v1/fans",
      "/api/v1/fans/profile",
      "/api/v1/settings",
      "/api/v1/audio/sources",
      "/api/v1/displays",
      "/api/v1/config/export",
    ]) {
      await expect(call("GET", path)).resolves.toBeDefined();
    }
  });

  it("answers buttons reachable in the example (fault dismiss, gpu-without-board, safe-start)", async () => {
    await expect(call("POST", "/api/v1/faults/test-key/dismiss")).resolves.toEqual({ ok: true });
    await expect(call("DELETE", "/api/v1/faults/test-key/dismiss")).resolves.toEqual({ ok: true });
    await expect(call("PUT", "/api/v1/fans/gpu-without-board", { enabled: true })).resolves.toMatchObject({
      gpu_fans_without_board: true,
    });
    const safe = (await call("PUT", "/api/v1/safe-start", { mode: "safe" })) as SafeStartAnswer;
    expect(safe.mode).toBe("safe");
    expect(safe.restarting).toBe(false);
  });
});
