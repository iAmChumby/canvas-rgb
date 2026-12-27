"use client";

import { useMemo } from "react";
import { effectNameOf } from "@/lib/status";
import { serviceDown, useSnap } from "@/lib/store";
import { usePeripheralCount } from "@/shell/peripheralCount";

/**
 * What the rail's rows say about the app right now.
 *
 * Every value comes from the daemon's own answers: the status, the devices, the effects, the
 * scenes, the fans, the displays and the peripherals. A value the daemon has not given is
 * absent, and the row that would carry it says nothing - a made-up figure is worse than a
 * quiet one.
 */
export interface RailValues {
  /** The active scene's name. */
  scene: string | null;
  /**
   * The running effect's name, for a daemon without scenes. With scenes every group plays its own
   * effect, so there is no one effect to name: the Effects row says nothing rather than show the
   * playing effect as if it were the one picked on that page.
   */
  effect: string | null;

  /** The lights are paused. */
  paused: boolean;
  /** The devices that are connected, and how many there are. */
  devices: { connected: number; total: number } | null;
  /** How many numeric displays the daemon sees. */
  displays: number | null;
  /** How many peripherals the adapters see. */
  peripherals: number | null;
  /** "BIOS" when the chip is under BIOS control, or the fan profile's name. */
  fans: string | null;
}

export function useRailData(): RailValues {
  const down = useSnap(serviceDown);
  const status = useSnap((s) => s.status);
  const effects = useSnap((s) => s.effects);
  const devices = useSnap((s) => s.devices);
  const displays = useSnap((s) => s.displays);
  const scenes = useSnap((s) => s.scenes);
  const fans = useSnap((s) => s.fans);
  const peripherals = usePeripheralCount();

  return useMemo(() => {
    // The service has stopped answering: no last reading is shown as current (#919 A-058).
    // One place decides it (`serviceDown`, from the store's `statusError` once the held
    // status is dropped), and every value below goes quiet together.
    if (down) {
      return { scene: null, effect: null, paused: false, devices: null, displays: null, peripherals: null, fans: null };
    }
    // The status names the active scene; the scenes list names it too, and answers first when
    // the status has not come yet.
    // Safe start's row says "Safe": the longer scene name would clip in the rail (#577).
    const scene = status?.safe_start?.active
      ? "Safe"
      : (status?.active_scene?.name ?? scenes?.scenes.find((x) => x.id === scenes.active)?.name ?? null);

    // A scene is named on the scene row, so no one effect's name goes on the Effects row.
    const effectId = status?.active_scene ? null : (status?.active_effects?.[0] ?? null);
    const effect = effectId ? effectNameOf(effects, effectId) : null;

    const deviceCounts = devices
      ? { connected: devices.filter((d) => d.connected).length, total: devices.length }
      : null;

    // The fans row says who is in charge of the chip: the BIOS, or the profile that is
    // running. On a board canvas-rgb only reads, that is unknown (#1085). A chip with no headers under the app's hand has nothing to say.
    const fanWord =
      fans && fans.headers.length > 0
        ? fans.read_only
          ? "Not controlled"
          : fans.headers.every((h) => h.on_bios)
            ? "BIOS"
            : fans.active_profile
        : null;

    return {
      scene,
      effect,
      paused: status?.power === "paused",
      devices: deviceCounts,
      displays: displays ? displays.length : null,
      peripherals,
      fans: fanWord,
    };
  }, [down, status, effects, devices, displays, scenes, fans, peripherals]);
}
