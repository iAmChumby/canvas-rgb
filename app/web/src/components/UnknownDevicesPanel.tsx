"use client";

import { useEffect, useId, useMemo, useRef, useState } from "react";
import { ArrowSquareOut, CaretRight, Check, Copy } from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { Panel } from "@/components/Panel";
import { useFocusTrap } from "@/components/useFocusTrap";
import { COPY_REFUSED, useClipboardCopy } from "@/lib/clipboard";
import { api } from "@/lib/endpoints";
import { openExternal } from "@/lib/host";
import { buildDeviceRequestUrl, defaultDeviceRequestDetails } from "@/lib/reportUrl";
import type { UnknownDevice } from "@/proto/UnknownDevice";
import type { UnknownDevicesResponse } from "@/proto/UnknownDevicesResponse";
import s from "./UnknownDevicesPanel.module.css";

const PREVIEW_NOTE =
  "This is what goes into the public request. Edit anything, then post it on GitHub.";

function hex4(value: number): string {
  return (value & 0xffff).toString(16).toUpperCase().padStart(4, "0");
}

function busWords(bus: UnknownDevice["bus"]): string {
  if (bus === "usb") return "USB";
  return bus === "bluetooth" ? "Bluetooth" : "Connection not known";
}

function deviceKey(d: UnknownDevice): string {
  return `${d.vid}:${d.pid}:${d.release}:${d.bus}`;
}

function DeviceRequestDialog({
  device,
  onClose,
}: {
  device: UnknownDevice;
  onClose: () => void;
}) {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const nameId = useId();
  const makerId = useId();
  const detailsId = useId();

  const [name, setName] = useState(device.product);
  const [maker, setMaker] = useState("");
  const [details, setDetails] = useState(() => defaultDeviceRequestDetails(device));
  const [openFailed, setOpenFailed] = useState(false);
  const clipboard = useClipboardCopy();

  useFocusTrap({ panelRef, onEscape: onClose });

  const built = useMemo(
    () => buildDeviceRequestUrl(device, { device: name, vendor: maker, details }),
    [device, name, maker, details],
  );

  const openGithub = () => {
    setOpenFailed(false);
    void openExternal(built.url).catch(() => setOpenFailed(true));
  };

  return (
    <div
      className={s.scrim}
      role="presentation"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        className={s.dialog}
        role="dialog"
        aria-modal="true"
        aria-label="Send a device request"
      >
        <div className={s.dialogHead}>
          <h2 className={s.dialogTitle}>Send a request</h2>
          <p className={s.intro}>{PREVIEW_NOTE}</p>
        </div>

        <div className={s.fields}>
          <div className={s.field}>
            <label className={s.label} htmlFor={nameId}>
              Device name
            </label>
            <input
              id={nameId}
              type="text"
              className={s.input}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
            {device.bus !== "usb" && (
              <span className={s.hint}>Check the name: it may contain yours.</span>
            )}
          </div>
          <div className={s.field}>
            <label className={s.label} htmlFor={makerId}>
              Maker
            </label>
            <input
              id={makerId}
              type="text"
              className={s.input}
              value={maker}
              placeholder="Maker name"
              onChange={(e) => setMaker(e.target.value)}
            />
          </div>
          <div className={`${s.field} ${s.fieldFull}`}>
            <label className={s.label} htmlFor={detailsId}>
              Request details
            </label>
            <textarea
              id={detailsId}
              className={s.textarea}
              value={details}
              onChange={(e) => setDetails(e.target.value)}
            />
          </div>
        </div>

        {built.shortened.length > 0 && (
          <p className={s.warn}>
            Shortened to fit: {built.shortened.join(", ")}. Copy request has the full text.
          </p>
        )}

        <div className={s.foot}>
          <Button
            variant="primary"
            size="sm"
            icon={<ArrowSquareOut size={14} />}
            onClick={openGithub}
          >
            Open GitHub to post
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={clipboard.copied ? <Check size={14} /> : <Copy size={14} />}
            onClick={() => void clipboard.copy(built.clipboardText)}
          >
            {clipboard.copied ? "Copied" : "Copy request"}
          </Button>
          <Button variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
        </div>

        <p className={s.outcome}>
          {openFailed
            ? "Could not open your browser. Press Copy request and paste it into a new request on GitHub."
            : clipboard.refused
              ? COPY_REFUSED
              : "Serial numbers, device paths and container ids are never put in this request."}
        </p>
      </div>
    </div>
  );
}

function DeviceList({
  items,
  label,
  onSelect,
}: {
  items: UnknownDevice[];
  label: string;
  onSelect: (device: UnknownDevice) => void;
}) {
  return (
    <ul className={s.list} aria-label={label}>
      {items.map((device) => {
        const meta = `${busWords(device.bus)}, ${hex4(device.vid)}:${hex4(device.pid)}`;
        return (
          <li key={deviceKey(device)} className={s.row} data-testid="unknown-device-row">
            <div className={s.info}>
              <span className={s.name}>{device.product}</span>
              <span className={`${s.meta} fig`}>{meta}</span>
            </div>
            <Button
              size="sm"
              className={s.action}
              onClick={() => onSelect(device)}
            >
              Send a request
            </Button>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * Lists unsupported HID devices reported by Windows (#1162), grouped into
 * "Not supported yet" (RGB candidates) and a folded "Other devices" section (when ambiguous).
 * Renders nothing when no unsupported device is found.
 * Opening a preview never touches the network; only pressing "Open GitHub to post"
 * hands the address to the browser.
 */
export function UnknownDevicesPanel({
  embedded = false,
  compact = false,
  className,
}: {
  /** Render without an outer Panel border when already inside a card. */
  embedded?: boolean;
  /** Narrow stacked row layout for the setup checklist column. */
  compact?: boolean;
  className?: string;
}) {
  const [data, setData] = useState<UnknownDevicesResponse | null>(null);
  const [selected, setSelected] = useState<UnknownDevice | null>(null);

  useEffect(() => {
    let live = true;
    api
      .unknownDevices()
      .then((res) => {
        if (live) setData(res);
      })
      .catch(() => {
        if (live) setData(null);
      });
    return () => {
      live = false;
    };
  }, []);

  const devices = data?.devices ?? [];
  const other = data?.other ?? [];
  const total = devices.length + other.length;

  if (data === null || total === 0) return null;

  const content = (
    <div className={[s.root, embedded ? s.embedded : "", compact ? s.compact : ""].filter(Boolean).join(" ")}>
      {embedded && (
        <div className={s.headingRow}>
          <h3 className={s.heading}>Not supported yet</h3>
          <span className={`${s.count} fig`}>{total}</span>
        </div>
      )}
      <div className={s.scroll}>
        {devices.length > 0 && (
          <DeviceList items={devices} label="Not supported yet" onSelect={setSelected} />
        )}
        {other.length > 0 && (
          <details className={s.otherFold}>
            <summary className={s.otherSummary}>
              <CaretRight size={13} weight="bold" className={s.otherCaret} aria-hidden="true" />
              <span>Other devices</span>
              <span className={`${s.count} fig`}>{other.length}</span>
            </summary>
            <div className={s.otherBody}>
              <DeviceList items={other} label="Other devices" onSelect={setSelected} />
            </div>
          </details>
        )}
      </div>
      {selected && <DeviceRequestDialog device={selected} onClose={() => setSelected(null)} />}
    </div>
  );

  if (embedded) return content;

  return (
    <Panel
      title="Not supported yet"
      className={className}
      actions={<span className={`${s.count} fig`}>{total}</span>}
    >
      {content}
    </Panel>
  );
}
