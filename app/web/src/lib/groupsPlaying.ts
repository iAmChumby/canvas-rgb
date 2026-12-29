import { getSnap } from "@/lib/store";

/**
 * The groups of the playing scene whose effect is one of these ids. A Save reloads what it wrote
 * on these groups only, named by id, because two groups may share a name.
 */
export function groupsPlaying(scenes: ReturnType<typeof getSnap>["scenes"], ...ids: (string | null)[]) {
  const scene = scenes?.scenes.find((s) => s.id === scenes.active);
  return (scene?.groups ?? []).filter((g) => g.plays.type === "effect" && ids.includes(g.plays.effect));
}

/** The same, read from the store as it is now: for work that runs after an await. */
export const groupsPlayingNow = (...ids: (string | null)[]) => groupsPlaying(getSnap().scenes, ...ids);
