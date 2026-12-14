// The HTML runtimes a saved stack starts, found the way the daemon finds a stack.
//
// A scene names a group's stack by its id (`stack:<name>`) or by its bare name, in any case and
// with spaces around it: the daemon's `Stacks::get` matches either, trimmed and ignoring ASCII
// case (crates/canvas-daemon/src/stacks.rs). The editor counts the same slots (`html_layers`
// from the stacks route, which counts a layer's HTML effect and its HTML mask), so its map is
// keyed both ways with the same folding. An id-only lookup reads a stack named by name, or in
// another case, as 0.

/** A stack reference as `Stacks::get` compares it: trimmed, ASCII case folded. */
export function stackRef(ref: string): string {
  return ref.trim().replace(/[A-Z]/g, (letter) => letter.toLowerCase());
}

/** One saved stack, as much as the count needs: the fields the stacks route gives. */
export interface SavedStackSlots {
  id: string;
  name: string;
  html_layers: number;
}

/**
 * The HTML slots of each saved stack, keyed by its id and by its name (both folded), so a scene
 * that names a stack either way finds the same count.
 */
export function stackSlots(stacks: SavedStackSlots[]): Map<string, number> {
  const slots = new Map<string, number>();
  for (const stack of stacks) {
    slots.set(stackRef(stack.id), stack.html_layers);
    slots.set(stackRef(stack.name), stack.html_layers);
  }
  return slots;
}

/** The HTML slots `ref` starts: 0 when no saved stack matches, as the daemon reads it. */
export function stackHtmlSlots(slots: Map<string, number>, ref: string): number {
  return slots.get(stackRef(ref)) ?? 0;
}
