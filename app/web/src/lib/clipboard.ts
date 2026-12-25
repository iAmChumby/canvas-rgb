// One way for every copy button in the editor to say what happened: the clipboard took the text
// ("Copied") or refused it (#926). A later refusal clears the earlier Copied, so a button never
// claims success beside the error line.

import { useCallback, useState } from "react";

/** The words shown beside a button when the clipboard refuses the copy. */
export const COPY_REFUSED = "The clipboard refused the copy.";

export interface ClipboardCopy {
  /** The last copy succeeded. */
  copied: boolean;
  /** The last copy was refused. */
  refused: boolean;
  /** Writes `text` to the clipboard and reports whether the browser took it. */
  copy: (text: string) => Promise<boolean>;
}

export function useClipboardCopy(): ClipboardCopy {
  const [copied, setCopied] = useState(false);
  const [refused, setRefused] = useState(false);
  const copy = useCallback(async (text: string) => {
    setRefused(false);
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      return true;
    } catch {
      setCopied(false);
      setRefused(true);
      return false;
    }
  }, []);
  return { copied, refused, copy };
}
