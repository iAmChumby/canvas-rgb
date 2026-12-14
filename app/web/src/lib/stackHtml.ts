// The HTML runtimes a saved stack starts, found the way the daemon finds a stack.
//
// A scene names a group's stack by its id (`stack:<name>`) or by its bare name, in any case and
// with spaces around it: the daemon's `Stacks::get` matches either, trimmed and ignoring ASCII
// case (crates/canvas-daemon/src/stacks.rs). The editor counts the same slots (`html_layers`
// from the stacks route, which counts a layer's HTML effect and its HTML mask), so its map is
// keyed both ways with the same folding. An id-only lookup reads a stack named by name, or in
// another case, as 0.

/** The characters Rust's `char::is_whitespace` trims: Unicode White_Space, which has U+0085 and
 *  not U+FEFF (JavaScript's `trim()` is the other way round on both). */
const RUST_SPACE = /[\t\n\v\f\r \u0085\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]/;

/** `ref` trimmed as Rust trims it (`str::trim`), so the editor matches what the daemon matches. */
function rustTrim(ref: string): string {
  let start = 0;
  let end = ref.length;
  while (start < end && RUST_SPACE.test(ref[start]!)) start += 1;
  while (end > start && RUST_SPACE.test(ref[end - 1]!)) end -= 1;
  return ref.slice(start, end);
}

/** A stack reference as `Stacks::get` compares it: trimmed, ASCII case folded. */
export function stackRef(ref: string): string {
  return rustTrim(ref).replace(/[A-Z]/g, (letter) => letter.toLowerCase());
}

/** One saved stack, as much as the count needs: the fields the stacks route gives. */
export interface SavedStackSlots {
  id: string;
  name: string;
  html_layers: number;
}

/**
 * The HTML slots of each saved stack, keyed by its id and by its name (both folded), so a scene
 * that names a stack either way finds the same count. A folded key keeps the first stack that
 * claimed it, as the daemon's `find` takes the first match and never a later one.
 */
export function stackSlots(stacks: SavedStackSlots[]): Map<string, number> {
  const slots = new Map<string, number>();
  const keepFirst = (key: string, count: number) => {
    if (!slots.has(key)) slots.set(key, count);
  };
  for (const stack of stacks) {
    keepFirst(stackRef(stack.id), stack.html_layers);
    keepFirst(stackRef(stack.name), stack.html_layers);
  }
  return slots;
}

/** The HTML slots `ref` starts: 0 when no saved stack matches, as the daemon reads it. */
export function stackHtmlSlots(slots: Map<string, number>, ref: string): number {
  return slots.get(stackRef(ref)) ?? 0;
}
