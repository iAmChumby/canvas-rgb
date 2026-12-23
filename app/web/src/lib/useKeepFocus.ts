// A control that takes itself away (the Undo key, a note that clears) must not drop the keyboard
// on the body: the focus goes to the next control after it, else the one before.

import { useLayoutEffect, type RefObject } from "react";

const CONTROLS = "a[href], button:not([disabled]), input:not([disabled]), select, textarea, [tabindex]:not([tabindex='-1'])";

/** Hands the focus on when `ref`'s element is taken off the page while it holds it. */
export function useKeepFocus(ref: RefObject<Element | null>): void {
  useLayoutEffect(() => {
    const el = ref.current;
    return () => {
      // Layout cleanups run while the element is still in the document.
      if (!el?.isConnected || !el.contains(document.activeElement)) return;
      const rest = [...document.querySelectorAll<HTMLElement>(CONTROLS)].filter(
        (c) => !el.contains(c) && !c.closest("[inert], [aria-hidden='true']"),
      );
      const after = rest.find((c) => el.compareDocumentPosition(c) & Node.DOCUMENT_POSITION_FOLLOWING);
      (after ?? rest.at(-1))?.focus();
    };
  }, [ref]);
}
