"use client";

import { useRef, type CSSProperties, type ReactNode } from "react";
import { Mnemonic } from "@/components/Mnemonic";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";

/**
 * A row of keys that answers Alt+letter (#723, AK-25): an inline prompt that is not a dialog of
 * its own (Replace / Cancel under the gallery or the builder). Its keys carry `data-access-key`
 * and show their letter with `KeyLabel`.
 */
export function AccessKeyRow({
  children,
  className,
  style,
}: {
  children: ReactNode;
  className?: string;
  style?: CSSProperties;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useAccessKeys(ref);
  return (
    <div ref={ref} className={className} style={style}>
      {children}
    </div>
  );
}

/** A key's label with its access letter underlined while Alt is held. */
export function KeyLabel({ text, letter }: { text: string; letter: string }) {
  const alt = useAltHeld();
  return alt ? <Mnemonic text={text} letter={letter} /> : <>{text}</>;
}
