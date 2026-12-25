"use client";

import { usePathname } from "next/navigation";
import { CrashScreen } from "@/components/CrashScreen";
import { PageTitle } from "@/shell/PageHeader";
import { routePageName } from "@/shell/pagePaths";

/**
 * A page threw while drawing. The rail and the strip around it are still up (#886), and the
 * strip keeps the route's name as its title (#936 A-263): the page that threw is unmounted, so
 * this is the one title in the slot.
 */
export default function PageError({ error }: { error: Error }) {
  const name = routePageName(usePathname());
  return (
    <>
      {name ? <PageTitle title={name} /> : null}
      <CrashScreen
        title="This page stopped working."
        hint="Your lights and fans are not stopped by this: the window does not drive them. The other pages still open. Reload to try this one again."
        error={error}
      />
    </>
  );
}
