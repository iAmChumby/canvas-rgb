"use client";

import { Copy, FileText } from "@phosphor-icons/react";
import { Button, Swap } from "@editor/components/Button";
import { fetchMarkdown } from "../../lib/clipboard.mjs";
import { useCopyStatus } from "../../lib/useCopyStatus";

const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";

/** The opencode-style pair on every docs page: copy the Markdown, or open it. */
export function PageActions({ mdPath, className = "" }: { mdPath: string; className?: string }) {
  const { at, copy, finish } = useCopyStatus(1800);
  const copyPage = async () => {
    try {
      const text = await fetchMarkdown(`${BASE}${mdPath}`);
      await copy(text);
    } catch {
      // The clipboard or the page fetch refused: say so beside the button (#926).
      finish(false);
    }
  };

  return (
    <div className={`page-actions ${className}`.trim()} aria-label="Page actions">
      <Button size="sm" icon={<Copy size={14} />} className="page-action" onClick={() => void copyPage()}>
        <Swap labels={["Copy page as Markdown", "Copied", "Copy failed"]} at={at} />
      </Button>
      <a className="page-action" href={`${BASE}${mdPath}`}>
        <FileText size={14} aria-hidden="true" />
        <span>View as Markdown</span>
      </a>
    </div>
  );
}
