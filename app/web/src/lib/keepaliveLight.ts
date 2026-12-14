// A light PATCH the browser finishes even when the page is already going (#740): a closed window
// cannot wait for a write, so the restore of the LED order rides the last request the page sends.
//
// This is the same shape as the close-time chain cancel (`cancelAndLeave` in `lib/endpoints.ts`):
// `keepalive` is a `fetch` option the shared `request` does not carry, so this one path takes the
// address and the token from the tray itself. The tray checks the listener when it hands them out,
// and `lib/api.ts` drops them on a network failure or a 401: the security rule is unchanged.

import { apiConfig, request } from "@/lib/api";
import { isDemo } from "@/lib/host";
import { routes } from "@/proto/routes";
import type { LightPatch } from "@/proto/LightPatch";

export async function patchLightAndLeave(id: string, patch: LightPatch): Promise<void> {
  const path = routes.light(id);
  if (isDemo()) {
    await request<unknown>("PATCH", path, patch).catch(() => undefined);
    return;
  }
  try {
    const config = await apiConfig();
    await fetch(config.base_url + path, {
      method: "PATCH",
      headers: { Authorization: `Bearer ${config.token}`, "Content-Type": "application/json" },
      body: JSON.stringify(patch),
      cache: "no-store",
      keepalive: true,
    });
  } catch {
    // The window is going: the change stays on the light and the next open offers to put it back.
  }
}
