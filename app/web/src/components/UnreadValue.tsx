"use client";

import { Tooltip } from "@/components/Tooltip";
import { NOT_READ_TIP, NOT_READ_WORDS } from "@/lib/peripherals";
import w from "@/components/UnreadValue.module.css";

/**
 * A setting the device did not report (#276): a dash in the place of its control, with the tooltip
 * "Not read from the device." It is a value that is unknown, so it offers nothing to change: a
 * default the device never held must not be written.
 *
 * The dash is plain text, not a Tab stop (AK-20, #723): activating it does nothing, so the keyboard
 * goes past it. Its meaning is on the page, not only in a hover (WR89): `words` stands beside the
 * dash ("speed not read"), and the screen reader hears the setting's full name either way.
 * `label` names the setting.
 */
export function UnreadValue({ label, words }: { label: string; words?: string }) {
  return (
    <Tooltip label={NOT_READ_TIP}>
      <span className="unread-value" data-role="unread-setting">
        <span aria-hidden="true">—</span>
        {words && (
          <span className={w.words} aria-hidden="true">
            {words}
          </span>
        )}
        <span className="sr-only">{`${label}: ${NOT_READ_WORDS}`}</span>
      </span>
    </Tooltip>
  );
}
