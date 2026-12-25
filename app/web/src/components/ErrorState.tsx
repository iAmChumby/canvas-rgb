"use client";

import { cutFocus } from "@/components/AppTooltip";
import { useId, useState, type CSSProperties, type ReactNode } from "react";
import {
  ArrowClockwise,
  Copy,
  FolderOpen,
  type Icon,
} from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { detailsOf, hintOf, messageOf } from "@/lib/errors";
import { isDemo, openLogsFolder } from "@/lib/host";
import s from "./ErrorState.module.css";

/**
 * The one anatomy for an error the editor shows (#576, item 2): what happened as the title,
 * the next step as the lead, and a key row for the actions that can be taken. The card reserves
 * its height so a late hint never moves the page. An error never lives only in a toast.
 *
 * Views hand over the caught value as `error`; the words are formed here. `message` is the title
 * the view wants over it, and the error's own words then stand under it as the detail. A daemon or
 * tray message is already scrubbed before it reaches the editor; `detail` is never used as the
 * report's `what-happened`.
 *
 * The compact exception (K2): a line that stands where the card cannot (a reserved row, a header,
 * a note over content the page kept) has no key row. It still says the next step in words
 * (`next`: the error's hint, else the view's own sentence), and its full anatomy is one tap away
 * (`details`), or the view says in a comment why none applies. The one key a compact line may
 * carry is its own retry (`onRetry`), unless its Details card already carries that key:
 * pressing it again is the next step, said as a key.
 */
export function ErrorState({
  message,
  hint,
  detail,
  error,
  version,
  onRetry,
  keys,
  onCopy,
  onOpenLogs,
  onSaveDiagnostics,
  onReport,
  logsEnabled,
  retryLabel = "Try again",
  retryIcon: RetryGlyph = ArrowClockwise,
  busy = false,
  compact = false,
  context,
  tooltip = false,
  next,
  details = false,
  lineRetry = false,
  showRaw = false,
  className,
  style,
  id,
}: {
  /** The title, when the view words it. Without one, the error's own words are the title. */
  message?: ReactNode | null;
  /** The scrubbed next step. Falls back to the hint on an `ApiFailure`. */
  hint?: string | null;
  /** A local detail. Defaults to the error's words when `message` is the title. */
  detail?: string | null;
  /** The caught value (a `Failure`): the title or detail, and the hint. */
  error?: unknown;
  /** The version appended by Copy error. */
  version?: string | null;
  onRetry?: () => void;
  /** Full card only: a key of the page's own, after the retry. */
  keys?: ReactNode;
  onCopy?: () => void;
  onOpenLogs?: () => void;
  onSaveDiagnostics?: () => void;
  onReport?: () => void;
  /** False outside the tray: the logs key stays "Open logs folder", disabled, with "Tray app only" beside it. */
  logsEnabled?: boolean;
  /** The retry key's words, when the retry is a different step ("Start again"). */
  retryLabel?: string;
  /** The full card's retry key icon, when the step is not doing it again. */
  retryIcon?: Icon;
  /** The retry is running: the key shows the wait and takes no second press. */
  busy?: boolean;
  /** An inline error in a row or a modal: the same anatomy, one line. */
  compact?: boolean;
  /** Compact only: the words in front of the error's own ("Rescan failed:"). */
  context?: string;
  /** Compact only: the whole line is also the tooltip, for a row that cuts it short. */
  tooltip?: boolean;
  /** Compact only: the next step said after the words, unless the error carries its own hint. */
  next?: string;
  /** Compact only: a Details key that opens the full card over what is below the line. */
  details?: boolean;
  /** Compact with `details`: the retry stands on the line as well, not only in the card. */
  lineRetry?: boolean;
  /** The card a Details key opened: it shows the raw error too. Copy error always carries it. */
  showRaw?: boolean;
  className?: string;
  style?: CSSProperties;
  id?: string;
}) {
  const said = error !== undefined && error !== null ? messageOf(error) : null;
  const title = message ?? said ?? "Something went wrong.";
  // A repeated sentence is dropped: the detail never says the title again (U5).
  const words = detail ?? (message != null ? said : null);
  const lead = hint ?? (error !== undefined ? hintOf(error) : null);
  const under = words && words !== title && words !== lead ? words : null;
  const raw = detailsOf(error);
  const [copied, setCopied] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);
  const [logsRefused, setLogsRefused] = useState<unknown>(null);
  const [open, setOpen] = useState(false);
  // The card the Details key opens carries this id, so the key can name what it expands.
  const detailsId = useId();
  const logs = logsEnabled ?? !isDemo();
  const openLogs =
    onOpenLogs ??
    (() => {
      setLogsRefused(null);
      void openLogsFolder().catch((e: unknown) => setLogsRefused(e));
    });

  const copy = async () => {
    const text = [title, lead, under, raw, version].filter(Boolean).join("\n");
    setCopyFailed(false);
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      onCopy?.();
    } catch {
      // A refused clipboard shows on the key row, never as a toast (#576).
      setCopyFailed(true);
    }
  };

  if (compact) {
    // A row-sized error still goes through this component; ErrorLine lives here, so no view
    // writes a bare error paragraph (F8/F9). With nothing to say the line stays, empty, so a
    // reserved row keeps its room.
    const body = message ?? said;
    const line = body !== null && context ? `${context} ${String(body)}` : body;
    const step = line !== null && next !== undefined ? (lead ?? next) : null;
    // The words end in a full stop before the next step starts.
    const stop = step !== null && typeof line === "string" && !/[.!?…]$/.test(line) ? "." : "";
    const whole = typeof line === "string" ? (step === null ? line : `${line}${stop} ${step}`) : undefined;
    return (
      <>
        <ErrorLine
          className={className}
          style={style}
          id={id}
          role="alert"
          title={tooltip ? whole : undefined}
        >
          {step === null ? (
            (line ?? "")
          ) : (
            <>
              <span>{line}</span>
              {stop} <span className={s.step}>{step}</span>
            </>
          )}
          {details && line !== null ? (
            <button type="button" className={s.link} aria-expanded={open} aria-controls={detailsId} onClick={() => setOpen(!open)}>
              {open ? "Hide details" : "Details"}
            </button>
          ) : null}
          {onRetry && line !== null && details && lineRetry ? (
            // A link like Details: a full key is taller than the row a note has.
            <button
              type="button"
              className={s.link}
              // Not `disabled`: that would drop the keyboard's focus. A press while it runs does nothing.
              aria-busy={busy || undefined}
              aria-disabled={busy || undefined}
              onClick={busy ? undefined : onRetry}
            >
              {retryLabel}
            </button>
          ) : null}
          {onRetry && line !== null && !details ? (
            <Button size="sm" variant="ghost" icon={<ArrowClockwise size={15} />} onClick={onRetry} busy={busy}>
              {retryLabel}
            </Button>
          ) : null}
        </ErrorLine>
        {details && open ? (
          <ErrorState
            message={message}
            error={error}
            hint={lead ?? next}
            onRetry={lineRetry ? undefined : onRetry}
            busy={busy}
            showRaw
            id={detailsId}
            className={s.over}
          />
        ) : null}
      </>
    );
  }

  return (
    <div
      className={[s.state, className].filter(Boolean).join(" ")}
      style={style}
      id={id}
      // The card a Details key opened is not an alert: its line already said the error, and an
      // alert would read the raw text out. It stays readable as a group (#794).
      role={showRaw && raw ? "group" : "alert"}
      aria-label={showRaw && raw ? "Error details" : undefined}
      data-anatomy="error-state"
    >
      <p className={s.title}>{title}</p>
      {lead ? <p className={s.lead}>{lead}</p> : null}
      {under ? <p className={s.detail}>{under}</p> : null}
      {showRaw && raw ? <p className={s.raw}>{raw}</p> : null}
      <div className={s.keys}>
        {onRetry ? (
          <Button size="sm" icon={<RetryGlyph size={15} />} onClick={onRetry} busy={busy}>
            {retryLabel}
          </Button>
        ) : null}
        {keys}
        <Button size="sm" variant="ghost" icon={<Copy size={15} />} onClick={() => void copy()}>
          {copied ? "Copied" : "Copy error"}
        </Button>
        <KeyRow
          icon={FolderOpen}
          label="Open logs folder"
          onClick={openLogs}
          disabled={!logs}
          title={logs ? undefined : "Tray app only"}
        />
        {!logs ? <span className={s.trayOnly}>Tray app only</span> : null}
        {onSaveDiagnostics ? (
          <KeyRow icon={FolderOpen} label="Save diagnostics" onClick={onSaveDiagnostics} />
        ) : null}
        {onReport ? <KeyRow icon={Copy} label="Report issue" onClick={onReport} /> : null}
        {copyFailed ? <span className={s.note}>The clipboard refused the copy.</span> : null}
        {logsRefused !== null ? <span className={s.note}>{messageOf(logsRefused)}</span> : null}
      </div>
    </div>
  );
}

/** One key on an error's key row: a compact ghost button, disabled when it cannot act. */
export function KeyRow({
  icon: Glyph,
  label,
  onClick,
  disabled = false,
  title,
}: {
  icon: Icon;
  label: string;
  onClick?: () => void;
  disabled?: boolean;
  title?: string;
}) {
  return (
    <Button
      size="sm"
      variant="ghost"
      icon={<Glyph size={15} />}
      onClick={onClick}
      disabled={disabled || !onClick}
      title={title}
    >
      {label}
    </Button>
  );
}

/**
 * The compact anatomy for an inline error line. It renders the same class the old bare
 * paragraphs used, so the look and the colour are unchanged; it exists so a view never writes
 * an error paragraph by hand.
 */
export function ErrorLine({
  children,
  id,
  role,
  title,
  style,
  className,
}: {
  children: ReactNode;
  id?: string;
  role?: string;
  title?: string;
  style?: CSSProperties;
  className?: string;
}) {
  return (
    <p
      className={["error-line", s.line, className].filter(Boolean).join(" ")}
      id={id}
      role={role}
      ref={title ? cutFocus : undefined}
      data-tip={title}
      data-tip-cut={title ? "" : undefined}
      style={style}
    >
      {children}
    </p>
  );
}
