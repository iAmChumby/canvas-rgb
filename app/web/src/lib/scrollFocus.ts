// A pane that scrolls must be reachable without a pointer (#886): while there is more in it than it
// shows, it takes a Tab stop, so the arrow keys and Page Down move it; while everything fits, it
// takes none. A ref callback, so it follows a pane that is drawn late.

/** The same slack the overflow check allows. */
const SLACK = 1;

export function scrollFocus(pane: HTMLElement | null): (() => void) | undefined {
  if (!pane || typeof ResizeObserver === "undefined") return undefined;
  const update = () => {
    const scrolls = pane.scrollHeight - pane.clientHeight > SLACK && getComputedStyle(pane).overflowY !== "visible";
    if (scrolls) pane.setAttribute("tabindex", "0");
    else pane.removeAttribute("tabindex");
  };
  const sizes = new ResizeObserver(update);
  const watch = () => {
    sizes.observe(pane);
    for (const child of Array.from(pane.children)) sizes.observe(child);
    update();
  };
  // What is in the pane arrives and leaves without the pane changing size.
  const tree = new MutationObserver(watch);
  tree.observe(pane, { childList: true, subtree: true });
  watch();
  return () => {
    sizes.disconnect();
    tree.disconnect();
  };
}
