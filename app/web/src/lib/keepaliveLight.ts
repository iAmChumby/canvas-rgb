// A light PATCH the browser finishes even when the page is already going (#740): a closed window
// cannot wait for a write, so the restore of the LED order rides the last request the page sends.
// It goes through the one close-time client, `sendAndLeave` in `lib/endpoints.ts`, which takes the
// address and the token from the tray: the security rule is unchanged.

import { sendAndLeave } from "@/lib/endpoints";
import { routes } from "@/proto/routes";
import type { LightPatch } from "@/proto/LightPatch";

export function patchLightAndLeave(id: string, patch: LightPatch): Promise<void> {
  return sendAndLeave("PATCH", routes.light(id), patch);
}
