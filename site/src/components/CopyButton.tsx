"use client";

import { Copy } from "@phosphor-icons/react";
import { Button, Swap } from "@editor/components/Button";
import { useCopyStatus } from "../lib/useCopyStatus";

/**
 * A button that copies the commands. The label swaps in place, so the button never changes
 * width under the pointer, and says "Copy failed" when the clipboard refuses the copy (#926).
 */
export function CopyButton({ text }: { text: string }) {
  const { at, copy } = useCopyStatus(2000);

  return (
    <Button size="sm" icon={<Copy size={16} />} onClick={() => void copy(text)}>
      <Swap labels={["Copy", "Copied", "Copy failed"]} at={at} />
    </Button>
  );
}
