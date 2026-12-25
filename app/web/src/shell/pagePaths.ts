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
 * Every page's own name, by route: the rail pages, Settings and Help, and the pages outside the
 * rail. The error page writes this name into the strip when a page threw before writing its own
 * (#936 A-263), and the window title is built from it.
 */
export const ROUTE_PAGE_NAMES: Record<string, string> = {
  "/": "Scenes",
  "/effects/": "Effects",
  "/devices/": "Devices",
  "/displays/": "Displays",
  "/peripherals/": "Peripherals",
  "/fans/": "Fans",
  "/settings/": "Settings",
  "/help/": "Help and About",
  "/updates/": "Updates",
  "/credits/": "Credits",
  "/patterns/": "Patterns",
};

/** The page's own name for a route, with or without the trailing slash, or null for no such page. */
export function routePageName(pathname: string | null | undefined): string | null {
  if (!pathname) return null;
  const withSlash = pathname.endsWith("/") ? pathname : `${pathname}/`;
  return ROUTE_PAGE_NAMES[withSlash] ?? null;
}
