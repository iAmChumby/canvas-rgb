"use client";

import "./globalStyles";
import { CrashScreen } from "@/components/CrashScreen";
import { readMotion, readTheme } from "@/shell/prefs";
import s from "@/components/CrashScreen.module.css";

/**
 * The frame itself threw, so this replaces the layout (#886): it brings its own faces, tokens and
 * theme. The layout's early scripts do not run for it, so the viewer's choices are read here.
 */
export default function AppError({ error }: { error: Error }) {
  const theme = readTheme();
  return (
    <html
      lang="en"
      data-theme={theme === "system" ? undefined : theme}
      data-motion={readMotion() === "reduced" ? "reduced" : undefined}
      suppressHydrationWarning
    >
      <body>
        <title>canvas-rgb</title>
        <main className={s.window}>
          <CrashScreen
            title="The editor stopped working."
            hint="Your lights and fans are not stopped by this: the window does not drive them. Reload to start the editor again."
            error={error}
          />
        </main>
      </body>
    </html>
  );
}
