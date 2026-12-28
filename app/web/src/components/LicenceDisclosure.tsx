"use client";

import type { ReactNode } from "react";
import { CaretRight } from "@phosphor-icons/react";
import { reflowLicenceText } from "@/lib/licenceText";

/**
 * The licence text behind one group of third-party notices. The full texts are
 * folded away: a page with 300 packages shows 11 summaries, not 300 expanded
 * blocks. The generated notices keep their upstream wrapping verbatim, so the
 * text is reflowed here into paragraphs that wrap to the container. Built on
 * the component layer, styled with the same tokens as the other disclosures,
 * and keyboard reachable without a raw HTML control in a view.
 */
export function LicenceDisclosure({
  label,
  text,
  children,
  open,
  onToggle,
  className,
  caretClassName,
  bodyClassName,
  paragraphClassName,
}: {
  label: string;
  text?: string;
  children?: ReactNode;
  open?: boolean;
  onToggle?: (open: boolean) => void;
  className?: string;
  caretClassName?: string;
  bodyClassName?: string;
  paragraphClassName?: string;
}) {
  const paragraphs = text !== undefined && children === undefined ? reflowLicenceText(text) : [];
  return (
    <details
      className={className}
      open={open}
      onToggle={onToggle ? (e) => onToggle(e.currentTarget.open) : undefined}
    >
      <summary>
        <CaretRight className={caretClassName} size={14} aria-hidden="true" />
        <span>{label}</span>
      </summary>
      <div className={bodyClassName}>
        {children ??
          paragraphs.map((paragraph, i) => (
            <p className={paragraphClassName} key={i}>
              {paragraph}
            </p>
          ))}
      </div>
    </details>
  );
}
