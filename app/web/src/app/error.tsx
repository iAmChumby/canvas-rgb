"use client";

import { CrashScreen } from "@/components/CrashScreen";

/** A page threw while drawing. The rail and the strip around it are still up (#886). */
export default function PageError({ error }: { error: Error }) {
  return (
    <CrashScreen
      title="This page stopped working."
      hint="Your lights and fans are not stopped by this: the window does not drive them. The other pages still open. Reload to try this one again."
      error={error}
    />
  );
}
