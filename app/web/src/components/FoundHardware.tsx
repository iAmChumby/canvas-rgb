"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  CircleHalf,
  Cpu,
  Eye,
  Fan,
  GameController,
  Keyboard,
  Lightbulb,
  Monitor,
  Mouse,
  Prohibit,
  Question,
  Thermometer,
  type Icon,
} from "@phosphor-icons/react";
import { Button, ButtonLink } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { Panel } from "@/components/Panel";
import { InlineSkeleton } from "@/components/Skeleton";
import { api } from "@/lib/endpoints";
import { caught, type Failure } from "@/lib/errors";
import { useMoreBelow } from "@/views/effects/useMoreBelow";
import type { HardwareKind } from "@/proto/HardwareKind";
import type { HardwareReport } from "@/proto/HardwareReport";
import type { HardwareRow } from "@/proto/HardwareRow";
import type { HardwareState } from "@/proto/HardwareState";
import s from "./FoundHardware.module.css";

const STATE_LABEL: Record<HardwareState, string> = {
  works: "Works",
  partly: "Partly",
  read_only: "Read only",
  not_controlled: "Not controlled",
  unknown: "Not known",
};

const STATE_ICON: Record<HardwareState, Icon> = {
  works: Check,
  partly: CircleHalf,
  read_only: Eye,
  not_controlled: Prohibit,
  unknown: Question,
};

const KIND_ICON: Record<HardwareKind, Icon> = {
  lights: Lightbulb,
  fans: Fan,
  temperatures: Thermometer,
  mouse: Mouse,
  controller: GameController,
  keyboard: Keyboard,
  display: Monitor,
};

const KIND_LABEL: Record<HardwareKind, string> = {
  lights: "Lights",
  fans: "Fans",
  temperatures: "Temperatures",
  mouse: "Mouse",
  controller: "Controller",
  keyboard: "Keyboard",
  display: "Display",
};

/** Full sentence shown on a row. */
function rowSummary(row: HardwareRow): string {
  const cannot = row.cannot?.trim();
  if (!cannot) return row.can;
  return `${row.can} ${cannot}`;
}

/**
 * "What canvas-rgb found" (#1186): one list of what canvas-rgb found on this PC and what it can
 * control. Used in Help and in the finished setup checklist. It opens no device and changes
 * nothing; the list scrolls inside its own pane so the page stays fixed (R1).
 */
export function FoundHardware({
  embedded = false,
  compact = false,
  className,
  onRequestDevice,
  requestHref = "#checklist",
}: {
  /** Render without an outer Panel border when already inside a card (setup checklist). */
  embedded?: boolean;
  /** Compact layout for the narrow setup checklist column. */
  compact?: boolean;
  className?: string;
  /** Called when the person presses the last-line device request link inside Setup. */
  onRequestDevice?: () => void;
  /** Anchor used in Help to jump straight to the existing device request panel (#1162). */
  requestHref?: string;
}) {
  const [report, setReport] = useState<HardwareReport | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const live = useRef(true);
  const scrollRef = useRef<HTMLDivElement>(null);
  const rows = report?.rows ?? [];
  useMoreBelow(scrollRef, String(rows.length));

  const fetchReport = useCallback(() => {
    void api
      .hardware()
      .then((res) => {
        if (!live.current) return;
        setFailure(null);
        setReport(res);
      })
      .catch((e: unknown) => {
        if (!live.current) return;
        setFailure(caught(e));
      });
  }, []);

  const load = useCallback(() => {
    setFailure(null);
    fetchReport();
  }, [fetchReport]);

  useEffect(() => {
    live.current = true;
    fetchReport();
    return () => {
      live.current = false;
    };
  }, [fetchReport]);

  const countLabel = report ? `${rows.length}` : undefined;

  const content = (
    <div
      className={[s.root, embedded ? s.embedded : "", compact ? s.compact : ""]
        .filter(Boolean)
        .join(" ")}
      data-testid="found-hardware"
    >
      {embedded && (
        <div className={s.headingRow}>
          <h3 className={s.heading}>What canvas-rgb found</h3>
          {countLabel !== undefined && <span className={`${s.count} fig`}>{countLabel}</span>}
        </div>
      )}

      {report?.note && <p className={s.note}>{report.note}</p>}

      {report?.board && (
        <p className={s.board} data-tip={report.board} data-tip-cut="">
          Motherboard: <span className="fig">{report.board}</span>
        </p>
      )}

      {failure ? (
        <ErrorState
          compact={compact}
          message="What canvas-rgb found could not be read."
          error={failure}
          hint="Try again once canvas-rgb answers."
          onRetry={load}
        />
      ) : report === null ? (
        <div className={s.scroll} aria-busy="true" aria-label="Loading found hardware">
          <div className={s.loading} data-testid="found-hardware-loading">
            <div className={s.loadingRow}>
              <InlineSkeleton width="18ch" />
              <InlineSkeleton width="8ch" />
            </div>
            <div className={s.loadingRow}>
              <InlineSkeleton width="22ch" />
              <InlineSkeleton width="10ch" />
            </div>
            <div className={s.loadingRow}>
              <InlineSkeleton width="16ch" />
              <InlineSkeleton width="9ch" />
            </div>
          </div>
        </div>
      ) : (
        <div className={s.scrollWrap}>
          <div className={s.scroll} ref={scrollRef}>
            {rows.length === 0 ? (
              <p className={s.empty}>Nothing reported yet.</p>
            ) : (
              <ul className={s.list} aria-label="What canvas-rgb found">
                {rows.map((row, index) => {
                  const KindGlyph = KIND_ICON[row.kind] ?? Cpu;
                  const StateGlyph = STATE_ICON[row.state] ?? Question;
                  const summary = rowSummary(row);
                  return (
                    <li
                      key={`${row.kind}:${row.name}:${index}`}
                      className={s.row}
                      data-state={row.state}
                      data-kind={row.kind}
                      data-testid="found-hardware-row"
                    >
                      <span
                        className={s.kindIcon}
                        aria-label={KIND_LABEL[row.kind]}
                        data-tip={KIND_LABEL[row.kind]}
                      >
                        <KindGlyph size={16} aria-hidden="true" />
                      </span>
                      <div className={s.body}>
                        <span className={s.name} data-tip={row.name} data-tip-cut="">
                          {row.name}
                        </span>
                        <span className={s.summary}>{summary}</span>
                      </div>
                      <span className={s.badge}>
                        <StateGlyph size={13} weight="bold" aria-hidden="true" />
                        {STATE_LABEL[row.state]}
                      </span>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
          <span className={s.moreCue} aria-hidden="true">More below ↓</span>
        </div>
      )}

      <div className={s.foot}>
        <span>Something missing?</span>
        {onRequestDevice ? (
          <Button size="sm" variant="ghost" onClick={onRequestDevice}>
            Send a device request.
          </Button>
        ) : (
          <ButtonLink
            href={requestHref}
            size="sm"
            variant="ghost"
            onClick={() => {
              if (!requestHref.startsWith("#")) return;
              document.getElementById(requestHref.slice(1))?.scrollIntoView({ block: "start" });
            }}
          >
            Send a device request.
          </ButtonLink>
        )}
      </div>
    </div>
  );

  if (embedded) return content;

  return (
    <Panel
      id="found-hardware"
      title="What canvas-rgb found"
      className={className}
      actions={
        countLabel !== undefined ? <span className={`${s.count} fig`}>{countLabel}</span> : undefined
      }
    >
      {content}
    </Panel>
  );
}
