import type { Metadata } from "next";
import "@fontsource-variable/schibsted-grotesk/index.css";
import "@fontsource-variable/jetbrains-mono/index.css";
import "@/styles/tokens.css";
import "@/styles/app.css";
import "@/styles/motion.css";
import "@/styles/hardware.css";
import "@/styles/loading.css";
import "@/styles/presets.css";
import "@/styles/update.css";
import "@/styles/scrollbars.css";
import "@/styles/notify.css";
import { Shell } from "@/shell/Shell";
import { OnboardingGate } from "@/views/editor/OnboardingGate";
import { RAIL_EARLY_SCRIPT } from "@/lib/railWidth";
import { PREVIEW_EARLY_SCRIPT } from "@/lib/previewMode";

export const metadata: Metadata = {
  // The shell writes the current page into document.title ("Scenes — canvas-rgb", #749);
  // the template here is the form a page title takes when a route ever exports its own.
  title: { default: "canvas-rgb", template: "%s — canvas-rgb" },
  description: "Lighting and fan controller: scenes, effects, devices, fans and settings.",
};

// Runs before first paint. The theme follows Windows by default: with no data-theme attribute the
// prefers-color-scheme rules in tokens.css apply, in the stylesheet itself, so the first paint is
// already right. Only an explicit "light" or "dark" choice (localStorage, per viewer) sets the
// attribute. The motion preference works the same way: "reduced" turns the editor's motion off.
// The rail's width works the same way too (#126): the width this viewer chose is put on the
// document before anything is painted, so the rail is the right width from the first frame and
// the page never jumps.
const THEME_SCRIPT = `try{var t=localStorage.getItem("canvas-rgb.theme");if(t==="light"||t==="dark"){document.documentElement.setAttribute("data-theme",t)}}catch(e){}try{var m=localStorage.getItem("canvas-rgb.motion");if(m==="reduced"){document.documentElement.setAttribute("data-motion","reduced")}}catch(e){}`;

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: THEME_SCRIPT }} />
        <script dangerouslySetInnerHTML={{ __html: RAIL_EARLY_SCRIPT }} />
        <script dangerouslySetInnerHTML={{ __html: PREVIEW_EARLY_SCRIPT }} />
      </head>
      <body>
        <Shell>{children}</Shell>
        <OnboardingGate />
      </body>
    </html>
  );
}
