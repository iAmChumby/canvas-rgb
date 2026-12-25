"use client";

import type { ReactNode } from "react";
import { useSnap } from "@/lib/store";
import { useSetupVisible } from "@/views/editor/flow";
import { useHeaderTakeover } from "@/views/editor/takeover";
import { SetupChecklist } from "@/views/setup/SetupChecklist";
import s from "@/views/setup/setup.module.css";

function SetupSurface({ onTroubleshoot }: { onTroubleshoot: () => void }) {
  return (
    <aside className={s.panel} aria-label="Setup checklist">
      <SetupChecklist onTroubleshoot={onTroubleshoot} />
    </aside>
  );
}

/**
 * The Scenes page with the checklist beside it: a right column on a wide window, a band above the
 * page in between. It never takes the window, so the page stays usable. The
 * wrapper is always there, so showing or hiding the checklist never remounts the page.
 */
export function SetupLayout({ children, onTroubleshoot }: { children: ReactNode; onTroubleshoot: () => void }) {
  const status = useSnap((st) => st.status);
  // One setup surface at a time (#750): the checklist waits while the header takeover is up.
  const headerTakeover = useHeaderTakeover();
  const visible = useSetupVisible(status) && !headerTakeover;
  return (
    <div className={s.frame} data-setup={visible ? "on" : "off"}>
      <div className={s.page}>{children}</div>
      {visible && <SetupSurface onTroubleshoot={onTroubleshoot} />}
    </div>
  );
}
