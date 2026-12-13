/**
 * The pages the tray can ask the editor to open, by the name the tray sends, and where each one
 * lives. There is no `layout` page any more (#310): Layout is gone, and the tray sends `scenes`.
 */
export const PAGE_PATHS: Record<string, string> = {
  scenes: "/",
  effects: "/effects/",
  devices: "/devices/",
  fans: "/fans/",
  settings: "/settings/",
  updates: "/updates/",
};

/**
 * The pages whose bar carries keys of its own: they render `PageActions` (a page's Save, Apply,
 * New effect, Undo/Redo, Import and so on). A page with actions holds the phone's second row in
 * every state, so its bar is one height from the frame the page is first drawn, whatever state it
 * is in (#586 R7, R8). A page's actions are fixed for the page, not for its state: Peripherals
 * draws no Apply until there is a change, and its bar does not change height when one is staged.
 */
export const PAGE_ACTIONS: Record<string, true> = {
  "/": true,
  "/effects/": true,
  "/fans/": true,
  "/peripherals/": true,
};

/** `/fans` and `/fans/` are the same page. */
export function pageHasBarActions(pathname: string): boolean {
  if (!pathname) return false;
  const withSlash = pathname.endsWith("/") ? pathname : `${pathname}/`;
  return PAGE_ACTIONS[withSlash] === true;
}
