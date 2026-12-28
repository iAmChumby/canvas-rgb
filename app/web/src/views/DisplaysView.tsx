"use client";
import { ErrorState } from "@/components/ErrorState";
import { StaleNotice } from "@/components/StaleNotice";

import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowClockwise, FloppyDisk, Plugs, WarningOctagon } from "@phosphor-icons/react";
import { AccessKeyRow, KeyLabel } from "@/components/AccessKeyRow";
import { Button } from "@/components/Button";
import { Checkbox } from "@/components/Checkbox";
import { EmptyState } from "@/components/EmptyState";
import { ErrorPanel, LoadFrame, type LoadState } from "@/components/Loading";
import { DisplayShape } from "@/components/LoadShapes";
import { NumberField } from "@/components/NumberField";
import { Field, Panel, StateDot } from "@/components/Panel";
import { Segmented } from "@/components/Segmented";
import { Select } from "@/components/Select";
import { InlineSkeleton } from "@/components/Skeleton";
import { api } from "@/lib/endpoints";
import { notify } from "@/components/Notify";
import { ApiFailure, caught, detailsOf, messageOf, type Failure } from "@/lib/errors";
import { SLOW_POLL_MS, refreshDisplays, retryDisplays, useSnap } from "@/lib/store";
import { useAnyTyped } from "@/lib/typedPending";
import { useUnsavedPage, type SaveResult } from "@/lib/useUnsavedPage";
import { CONFLICT_MESSAGE, removedMessage, staleWriteOf } from "@/lib/staleWrite";
import type { DisplayConfig } from "@/proto/DisplayConfig";
import type { DisplaySource } from "@/proto/DisplaySource";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { DisplayUnit } from "@/proto/DisplayUnit";
import type { FansStatus } from "@/proto/FansStatus";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { useTweenNumber } from "@/components/Motion";
import { BarContextMirror, PageTitle } from "@/shell/PageHeader";
import { isFanTestJudging } from "@/views/fans/FanTestPanel";
import s from "@/views/DisplaysView.module.css";

/** How long a forgotten setup's Undo offer stands (#473), as on the Effects page. */
const UNDO_MS = 8000;

/** The source of a display, as one string: the picker works on keys, not on the spine's shape. */
function sourceKey(source: DisplaySource): string {
  switch (source.kind) {
    case "cpu_temp":
      return "cpu_temp";
    case "gpu_temp":
      return "gpu_temp";
    case "board_temp":
      return `board:${source.sensor}`;
    case "fan_rpm":
      return `fan:${source.header}`;
    case "fixed":
      return "fixed";
    case "api":
      return "api";
  }
}

function sourceFromKey(key: string, current: DisplaySource): DisplaySource {
  if (key === "cpu_temp") return { kind: "cpu_temp" };
  if (key === "gpu_temp") return { kind: "gpu_temp" };
  if (key.startsWith("board:")) return { kind: "board_temp", sensor: key.slice("board:".length) };
  if (key.startsWith("fan:")) return { kind: "fan_rpm", header: key.slice("fan:".length) };
  if (key === "fixed") {
    return { kind: "fixed", value: current.kind === "fixed" ? current.value : 0 };
  }
  return { kind: "api" };
}

/** A fan RPM is a whole number: the daemon refuses decimals with one. */
function isRpm(source: DisplaySource): boolean {
  return source.kind === "fan_rpm";
}

/**
 * True for the sources the daemon reads from a sensor: only those are converted to °F
 * (crates/canvas-daemon/src/displays.rs, `display_value`). A fan speed is a count, and a fixed
 * or externally set number is shown as given, whatever the unit says.
 */
function fromSensor(source: DisplaySource): boolean {
  return source.kind === "cpu_temp" || source.kind === "gpu_temp" || source.kind === "board_temp";
}

/** The saved source in words, for a sentence that names what Stop would forget. */
function sourceWords(source: DisplaySource): string {
  switch (source.kind) {
    case "cpu_temp":
      return "CPU temperature";
    case "gpu_temp":
      return "GPU temperature";
    case "board_temp":
      return `${source.sensor} (board sensor)`;
    case "fan_rpm":
      return `${source.header} fan speed`;
    case "fixed":
      return "a fixed number";
    case "api":
      return "another app";
  }
}

/**
 * The digits the pump head shows, the way the adapter writes them: four positions, the first one
 * blank only when it is a leading zero, and the decimal point before the last digit in the
 * temperature mode. A value that does not fit is refused by the adapter, so it is refused here
 * too.
 */
export function displayDigits(
  value: number | null,
  digits: number,
  decimals: number,
  temperature: boolean,
): { cells: (string | null)[]; dot: boolean; fits: boolean } {
  if (value === null) return { cells: [], dot: false, fits: true };
  // A digit count of 0 is the daemon's "not found": the count is unknown, so nothing fits or
  // fails to fit (#920 A-146). The readout says not connected instead.
  if (digits <= 0) return { cells: [], dot: false, fits: false };
  if (value < 0) return { cells: [], dot: false, fits: false };
  const scaled = temperature
    ? decimals === 0
      ? Math.round(value) * 10
      : Math.round(value * 10)
    : Math.round(value);
  if (scaled > 10 ** digits - 1) return { cells: [], dot: false, fits: false };
  const text = String(scaled).padStart(digits, "0");
  const cells = text.split("").map((ch, i) => (i === 0 && ch === "0" ? null : ch));
  return { cells, dot: temperature, fits: true };
}

/** The big readout: the display's own number, as the pump head shows it. */
export function DigitReadout({
  value,
  digits,
  decimals,
  temperature,
  unit,
  pending = false,
}: {
  value: number | null;
  digits: number;
  decimals: number;
  temperature: boolean;
  unit: DisplayUnit;
  /** The sensors have not been read yet: the readout is a placeholder, not "No reading yet". */
  pending?: boolean;
}) {
  const target = displayDigits(value, digits, decimals, temperature);
  // The number counts first and is split into digits after, so each digit rolls through its
  // values. The tenths of a temperature count in tenths.
  const counted = useTweenNumber(value ?? 0, undefined, temperature && decimals > 0 ? 1 : 0);
  const live = displayDigits(value === null ? null : counted, digits, decimals, temperature);
  const shown = live.fits ? live : target;
  const mark = temperature ? (unit === "celsius" ? "°C" : "°F") : "RPM";
  if (digits <= 0) {
    return (
      <div className="digit-readout" data-blank="true">
        <span className="digit-readout-empty">Not connected</span>
      </div>
    );
  }
  if (value === null) {
    return (
      <div className="digit-readout" data-blank="true" aria-busy={pending || undefined}>
        {pending ? (
          <InlineSkeleton width="9ch" />
        ) : (
          <span className="digit-readout-empty">No reading yet</span>
        )}
      </div>
    );
  }
  if (!shown.fits) {
    return (
      <div className="digit-readout" data-blank="true">
        <span className="digit-readout-empty">The number does not fit</span>
      </div>
    );
  }
  return (
    <div className="digit-readout" role="img" aria-label={`Would show ${value} ${mark}`}>
      {shown.cells.map((cell, i) => (
        <Fragment key={i}>
          <span className="digit" data-blank={cell === null ? "true" : "false"}>
            {cell ?? ""}
          </span>
          {/* The dot has its own slot between the last two cells, outside both of them. It is
              there for every reading in the temperature mode, so the row never moves. */}
          {shown.dot && i === shown.cells.length - 2 ? (
            <span className="digit-dot-slot" aria-hidden="true">
              <span className="digit-dot" />
            </span>
          ) : null}
        </Fragment>
      ))}
      <span className="digit-unit">{mark}</span>
    </div>
  );
}

/**
 * The number a display would show with this source, read from the same sensors the daemon reads:
 * the fan service's temperatures and the header speeds. It is a preview: the daemon's own value
 * is the one in the readout when the source is saved.
 */
function previewValue(
  source: DisplaySource,
  unit: DisplayUnit,
  fans: FansStatus | null,
  apiValue: number | null,
): number | null {
  let value: number | null = null;
  if (source.kind === "fixed") value = source.value;
  else if (source.kind === "api") value = apiValue;
  else if (source.kind === "cpu_temp") {
    value = fans?.temps.find((t) => t.source.type === "cpu")?.celsius ?? null;
  } else if (source.kind === "gpu_temp") {
    value = fans?.temps.find((t) => t.source.type === "gpu")?.celsius ?? null;
  } else if (source.kind === "board_temp") {
    value =
      fans?.temps.find((t) => t.source.type === "board" && t.source.name === source.sensor)?.celsius ??
      null;
  } else {
    if (isFanTestJudging(fans?.test)) return null;
    value = fans?.headers.find((h) => h.id === source.header)?.rpm ?? null;
  }
  // Only a sensor temperature is converted: the daemon leaves a fan speed, a fixed number and an
  // externally set one alone in Fahrenheit mode.
  if (value !== null && unit === "fahrenheit" && fromSensor(source)) value = value * 9 / 5 + 32;
  return value;
}

/** What leaving the page asks of a card with an edit that is not saved. */
interface CardEdit {
  save: () => Promise<SaveResult>;
  discard: () => void;
}

/** One display: what it shows now, and the source it is driven from. */
function DisplayCard({
  row,
  fans,
  fansLoading,
  onEdit,
}: {
  row: DisplayStatus;
  fans: FansStatus | null;
  /** The fan and sensor read has not answered yet: sensor-driven values are unknown, not absent. */
  fansLoading: boolean;
  /** Says whether this card holds an edit that is not saved: null when it does not. */
  onEdit: (id: string, edit: CardEdit | null) => void;
}) {
  const [draft, setDraft] = useState<DisplayConfig>(row.config);
  const [doing, setDoing] = useState<"save" | "stop" | null>(null);
  const busy = doing !== null;
  const [error, setError] = useState<Failure | null>(null);
  // Which key the error belongs to, so the line under the head can name it.
  const [failed, setFailed] = useState<"save" | "stop">("save");
  // Stop forgets the saved setup: it asks once, in the card, before it does.
  const [confirmingStop, setConfirmingStop] = useState(false);
  /** Stop found nothing saved: said as a plain fact, not as a failure. */
  const [nothingSaved, setNothingSaved] = useState(false);
  const savedKey = JSON.stringify(row.config);
  // The draft follows the daemon's config, from here or from the CLI, only while nothing was
  // edited since the config it started from, or since it was sent: a later edit stays (#473).
  const [seen, setSeen] = useState(savedKey);
  const [sent, setSent] = useState<string | null>(null);
  if (savedKey !== seen) {
    setSeen(savedKey);
    setSent(null);
    // What was said about the config before this one goes with it.
    setError(null);
    setNothingSaved(false);
    setConfirmingStop(false);
    if (JSON.stringify(draft) === (sent ?? seen)) setDraft(row.config);
  }

  const boardSensors = (fans?.temps ?? []).filter((t) => t.source.type === "board");

  const options = useMemo(
    () => [
      { value: "cpu_temp", label: "CPU temperature" },
      { value: "gpu_temp", label: "GPU temperature" },
      ...boardSensors.map((t) => ({
        value: `board:${t.source.type === "board" ? t.source.name : ""}`,
        label: `${t.label} (board sensor)`,
      })),
      ...(fans?.headers ?? []).map((h) => ({ value: `fan:${h.id}`, label: `${h.label} (fan RPM)` })),
      { value: "fixed", label: "A fixed number" },
      { value: "api", label: "Set by another app" },
    ],
    [boardSensors, fans],
  );

  // Whether a config is stored for this display (#920 A-053): the daemon says so in `saved`.
  // A saved display that is unplugged, held by the vendor app or reading no sensor shows
  // nothing, and stayed "Unsaved" after a successful Save until the head happened to write
  // again. An older daemon sends no `saved`; then the head being written to is the only sign.
  const stored = row.saved ?? row.shown !== null;
  // An edit is what leaving would lose; a display with nothing stored is "Unsaved" without one.
  const edited = JSON.stringify(draft) !== savedKey;
  const dirty = edited || !stored;
  const rpm = isRpm(draft.source);
  const temperature = !rpm;
  // What the pump head would show with the source in the editor, in the unit it is written in.
  const preview = previewValue(draft.source, draft.unit, fans, row.shown?.value ?? null);
  const shown = row.shown;
  const hideShownRpm = shown?.mode === "fan_rpm" && isFanTestJudging(fans?.test);
  // A source that reads a sensor has no value yet while the sensors are being read: unknown, not "—".
  const sensorSource = draft.source.kind !== "fixed" && draft.source.kind !== "api";
  const sensorsPending = fansLoading && sensorSource;
  const blockedBy = row.info.blocked_by;

  // The person's edits, counted: the card replaces the draft object when the config follows a
  // save, so comparing drafts cannot say whether the person changed something (#473).
  const edits = useRef(0);

  const set = (patch: Partial<DisplayConfig>) => {
    edits.current += 1;
    setDraft((prev) => ({ ...prev, ...patch }));
    setError(null);
  };

  // The write that is out: the leave prompt waits for it rather than sending again.
  const writing = useRef<Promise<SaveResult> | null>(null);
  // True when what is on screen is saved. A write already out is waited for, not sent again.
  const save = () => {
    if (writing.current) return writing.current;
    const sent = write().finally(() => {
      writing.current = null;
    });
    writing.current = sent;
    return sent;
  };

  const write = async () => {
    setDoing("save");
    setFailed("save");
    setError(null);
    setNothingSaved(false);
    setSent(JSON.stringify(draft));
    const at = edits.current;
    try {
      // A stored config saves at the rev it was read at (#473); a display with nothing saved
      // yet sends none, and the daemon creates it.
      await api.putDisplay(row.info.id, draft, stored ? draft.rev : undefined);
      await refreshDisplays();
      // An edit made while the write was out is not saved.
      return edits.current === at ? "saved" : "edited";
    } catch (e) {
      // Nothing was saved, so nothing counts as sent.
      setSent(null);
      // Another window saved this display first (#473). The edit stays on the card and is now
      // made from what that window saved, so a second Save is the person's own choice. The list
      // is read first: a config that changes clears what was said about the one before it.
      const stale = staleWriteOf<DisplayConfig>(e);
      if (stale) {
        await refreshDisplays();
        setDraft((prev) => ({ ...prev, rev: stale.current?.rev }));
        setError(new Error(stale.current ? CONFLICT_MESSAGE : removedMessage("display setup")));
        return "failed";
      }
      setError(caught(e));
      return "failed";
    } finally {
      setDoing(null);
    }
  };

  const id = row.info.id;
  useEffect(() => {
    onEdit(id, edited ? { save, discard: () => setDraft(row.config) } : null);
  });
  useEffect(() => () => onEdit(id, null), [id, onEdit]);

  const stop = async () => {
    setConfirmingStop(false);
    setDoing("stop");
    setFailed("stop");
    setError(null);
    setNothingSaved(false);
    try {
      // The saved config as it stands, held before the forget: Undo puts exactly this back
      // (#473). Unsaved edits in the draft were never the service's to forget.
      const held = stored ? { ...row.config, source: { ...row.config.source } } : null;
      await api.deleteDisplay(row.info.id);
      await refreshDisplays();
      if (held) {
        let used = false;
        const putBack = async () => {
          if (used) return;
          used = true;
          try {
            // The list always names the display; `saved` says whether it has a setup again.
            const now = (await api.displays()).find((d) => d.info.id === row.info.id);
            if (now?.saved) throw new Error(`${row.info.name} has a new setup now, so the old one was not put back.`);
            await api.putDisplay(row.info.id, held);
            await refreshDisplays();
          } catch (e) {
            used = false;
            throw e;
          }
        };
        notify(`Forgot ${row.info.name}'s setup`, "info", {
          label: "Undo",
          onClick: () => void putBack().catch((e: unknown) => notify(messageOf(e), "down")),
        }, { lifeMs: UNDO_MS });
      }
    } catch (e) {
      // The list cannot say whether a display that shows nothing has a saved setup (a saved one
      // whose sensor reads nothing looks the same as one never saved). The daemon answers 404 for
      // the second: there was nothing to forget, so that is the outcome, not an error.
      if (e instanceof ApiFailure && e.status === 404) setNothingSaved(true);
      else setError(caught(e));
    } finally {
      setDoing(null);
    }
  };

  return (
    <Panel
      className="display-panel"
      title={row.info.name}
      actions={
        // The state and the keys that change it stand together in the head, beside the display
        // they belong to.
        <span className="rd-display-head">
          {/* The daemon measures whether the vendor app holds the display (#14); the editor only
              repeats it. `blocked_by` wins over the plain connected flag. */}
          <StateDot tone={blockedBy ? "warn" : row.info.connected ? "ok" : "down"}>
            {blockedBy ? `waiting for ${blockedBy}` : row.info.connected ? "connected" : "not connected"}
          </StateDot>
          {/* Stop forgets a saved setup. It is offered on every display: one that shows nothing may
              still have a saved setup (its sensor reads nothing), which the list cannot tell apart
              from one never saved, so the confirm and the answer say which it was. */}
          <span className="rd-display-actions">
            <Button variant="ghost" busy={doing === "stop"} disabled={busy && doing !== "stop"} onClick={() => setConfirmingStop(true)}>
              Stop driving
            </Button>
          </span>
        </span>
      }
    >
      {/* A failed key's message stands under the head, full width, above the readout and the
          settings: it belongs to the whole card, not to the setting that happens to be last. */}
      {nothingSaved && (
        <p className="mute" role="status">
          Nothing was saved for this display, so there was nothing to forget.
        </p>
      )}
      {error && (
        // The opened Details card hangs under this box, not under the page.
        <div className={s.errorHost}>
          <ErrorState
            compact
            className={s.saveError}
            context={failed === "stop" ? "Stop failed:" : "Save failed:"}
            error={error}
            // The raw error sits behind Details, with Copy error and Try again (#794).
            details={detailsOf(error) !== null}
            onRetry={() => {
              void (failed === "stop" ? stop() : save());
            }}
            busy={busy}
          />
        </div>
      )}
      {/* Stop forgets the saved setup, so it says what it will forget and asks once. */}
      {confirmingStop && (
        <div className="confirm slide-in" role="alert">
          {stored ? (
            <span>
              Stop driving <span className="fig" style={{ color: "var(--ink)" }}>{row.info.name}</span>? Its saved
              source ({sourceWords(row.config.source)}) will be forgotten and the head will show nothing until you
              set one again.
            </span>
          ) : (
            <span>
              Forget the setup saved for <span className="fig" style={{ color: "var(--ink)" }}>{row.info.name}</span>,
              if it has one? The head will show nothing until you set a source again.
            </span>
          )}
          <AccessKeyRow className="row-wrap" style={{ marginLeft: "auto" }}>
            <Button size="sm" variant="danger" busy={doing === "stop"} data-access-key="s" aria-keyshortcuts="Alt+S" onClick={() => void stop()}>
              <KeyLabel text="Stop and forget" letter="s" />
            </Button>
            <Button size="sm" variant="ghost" data-access-key="k" aria-keyshortcuts="Alt+K" onClick={() => setConfirmingStop(false)}>
              <KeyLabel text="Keep driving" letter="k" />
            </Button>
          </AccessKeyRow>
        </div>
      )}
      {/* The slot keeps the notice's height in every state (min-height in CSS), so the card does
          not move when the vendor app starts or exits. Idle, it is an empty block: no vendor
          sentence in the DOM or the accessibility tree. */}
      <div className="display-notice-slot">
        {blockedBy ? (
          <p className="rule rule-warn display-notice" role="status">
            <WarningOctagon size={16} weight="fill" aria-hidden="true" /> {blockedBy} is running, so
            canvas-rgb leaves the display alone until it closes.
          </p>
        ) : null}
      </div>
      <div className="display-card">
        <div className="display-readout">
          {/* The big number is what the source would read, not what the display shows: it says so,
              and the line under it says what the display shows now. */}
          <p className="readout-caption">
            <span className="readout-caption-title">Preview</span>
          </p>
          <DigitReadout
            value={preview}
            digits={row.info.digits}
            decimals={draft.decimals}
            temperature={temperature}
            unit={draft.unit}
            pending={sensorsPending && preview === null}
          />
          <p className="readout-now" aria-busy={(sensorsPending && shown?.value === null) || undefined}>
            <span className="readout-now-label">Now</span>
            {shown ? (
              <>
                {" "}
                <span className="fig">
                  {hideShownRpm || shown.value === null ? (sensorsPending && !hideShownRpm ? <InlineSkeleton width="4ch" /> : "—") : <AnimatedNumber value={shown.value} decimals={shown.mode === "temperature" ? draft.decimals : 0} />} {shown.mode === "temperature" ? (shown.unit === "celsius" ? "°C" : "°F") : "RPM"}
                </span>
                {shown.blink ? " · blinking" : ""}
              </>
            ) : (
              <> not driven</>
            )}
          </p>
          {row.info.digits > 0 && (
            <p className="mute display-readout-note fig">
              {row.info.digits} digits · {row.info.max_decimals} decimal
              {row.info.max_decimals === 1 ? "" : "s"}
            </p>
          )}
        </div>

        <div className="display-controls">
          <Field label="Source">
            <Select
              label={`${row.info.name} source`}
              value={sourceKey(draft.source)}
              options={options}
              loading={sensorsPending}
              onChange={(key) => {
                const source = sourceFromKey(key, draft.source);
                set({ source, decimals: isRpm(source) ? 0 : draft.decimals });
              }}
            />
          </Field>

          {draft.source.kind === "fixed" && (
            <Field label="Value">
              <NumberField
                label="The fixed number"
                min={0}
                max={9999}
                step={1}
                value={draft.source.value}
                onCommit={(v) => set({ source: { kind: "fixed", value: v } })}
              />
            </Field>
          )}

          {/* A fan speed is a count in RPM: it has no temperature unit and no decimals (the
              daemon refuses a fan RPM with one). The controls come back with a temperature. */}
          {!rpm && (
            <>
              <Field label="Unit">
                <Segmented<DisplayUnit>
                  label={`${row.info.name} unit`}
                  value={draft.unit}
                  options={[
                    { value: "celsius", label: "°C" },
                    { value: "fahrenheit", label: "°F" },
                  ]}
                  onChange={(unit) => set({ unit })}
                />
              </Field>

              <Field label="Decimals">
                <Segmented<"0" | "1">
                  label={`${row.info.name} decimals`}
                  value={String(draft.decimals) as "0" | "1"}
                  options={[
                    { value: "0", label: "0" },
                    { value: "1", label: "1" },
                  ]}
                  onChange={(v) => set({ decimals: Number(v) })}
                />
              </Field>
            </>
          )}

          <Field label="Blink at">
            <span className="row-wrap">
              {/* A check box, not a switch: this waits for Save (a switch promises it applies). */}
              <Checkbox
                label={`${row.info.name} blinks`}
                checked={draft.blink_above !== null}
                onToggle={() => set({ blink_above: draft.blink_above === null ? 60 : null })}
              />
              {draft.blink_above !== null && (
                <NumberField
                  label="The blink threshold"
                  min={0}
                  max={9999}
                  step={1}
                  value={draft.blink_above}
                  unit={rpm ? "RPM" : "°"}
                  onCommit={(v) => set({ blink_above: v })}
                />
              )}
            </span>
          </Field>
        </div>
      </div>
      {/* The key that commits the settings closes the flow, under them, not above them. */}
      <div className={s.commit}>
        <span className={`mute ${s.unsaved}`} data-on={dirty ? "true" : "false"} aria-hidden={!dirty || undefined}>
          Unsaved
        </span>
        <Button variant="primary" icon={<FloppyDisk size={16} weight="bold" />} busy={doing === "save"} disabled={!dirty || (busy && doing !== "save")} onClick={() => void save()}>
          Save
        </Button>
      </div>
    </Panel>
  );
}

export function DisplaysView() {
  const displays = useSnap((s) => s.displays);
  const displaysError = useSnap((s) => s.displaysError);
  const displaysUnsupported = useSnap((s) => s.displaysUnsupported);
  const fans = useSnap((s) => s.fans);
  const fansError = useSnap((s) => s.fansError);
  // The first read of the sensors has neither answered nor failed.
  const fansLoading = fans === null && fansError === null;
  // A load that is in flight after a Try again: the frame shows its placeholder until it ends.
  const retrying = useSnap((s) => s.pending.includes("displays"));

  // One frame in every state, so the page keeps its shape: the card that is coming, the error
  // and the empty states all stand where the card stands. A refresh that failed after the cards
  // were read keeps them: the page says they may be old instead of taking them away.
  const stale = displays !== null && displaysError !== null && !displaysUnsupported;
  const state: LoadState = displaysUnsupported
    ? "empty"
    : displays === null
      ? displaysError && !retrying
        ? "error"
        : "loading"
      : displays.length === 0
        ? "empty"
        : "ready";

  // How many displays are there, and how many of them are there: the strip says it in one line.
  const connectedCount = displays?.filter((d) => d.info.connected).length ?? 0;

  // The cards with an edit that is not saved: one guard and one prompt for the whole page.
  const edits = useRef(new Map<string, CardEdit>());
  const [dirty, setDirty] = useState(false);
  const onEdit = useCallback((id: string, edit: CardEdit | null) => {
    if (edit) edits.current.set(id, edit);
    else edits.current.delete(id);
    setDirty(edits.current.size > 0);
  }, []);
  const typing = useAnyTyped();
  const prompt = useUnsavedPage({
    dirty: dirty || typing,
    sentinel: "canvasRgbDisplaysGuard",
    subject: "display",
    save: async () => {
      const results: SaveResult[] = [];
      for (const edit of [...edits.current.values()]) results.push(await edit.save());
      if (results.includes("failed")) return "failed";
      return results.includes("edited") ? "edited" : "saved";
    },
    discard: () => edits.current.forEach((edit) => edit.discard()),
  });

  return (
    <div className="rd-page rd-displays">
      <PageTitle
        title="Displays"
        contextBusy={displays === null && !displaysError}
        context={
          displays === null ? (
            // Not read yet: "0 connected" would be a count of nothing drawn as a fact (#920 sibling).
            displaysError ? undefined : <InlineSkeleton width="16ch" />
          ) : (
            <>{connectedCount} connected</>
          )
        }
      />
      {displays && <BarContextMirror className="fig">{connectedCount} connected</BarContextMirror>}

      <StaleNotice
        area="displays"
        message="The displays may be out of date."
        error={stale ? displaysError : null}
        everyMs={SLOW_POLL_MS}
        onRetry={() => void retryDisplays()}
      />

      <LoadFrame
        className="rd-displays-grid"
        state={state}
        shape={<DisplayShape />}
        label="Reading the displays"
        error={
          <ErrorPanel
            title="The displays could not be read"
            summary="canvas-rgb could not read the displays. Try the read again."
            error={displaysError}
            onRetry={() => void retryDisplays()}
          />
        }
        empty={
          <Panel>
            {displaysUnsupported ? (
              // The daemon answered 404: it is older than the display support. That is a version
              // to fix, not a failure, so it does not read like one.
              <EmptyState
                icon={<ArrowClockwise size={22} />}
                title="canvas-rgb needs an update for displays"
                action={
                  <Button size="sm" onClick={() => void refreshDisplays()}>
                    Check again
                  </Button>
                }
              >
                The service running is older than this page; update canvas-rgb to set a display up.
              </EmptyState>
            ) : (
              // An empty list means no display was found and none is saved: the message says
              // that cause, and offers the read again that can find a newly plugged-in one.
              <EmptyState
                icon={<Plugs size={22} />}
                title="No display found"
                action={
                  <Button size="sm" onClick={() => void refreshDisplays()}>
                    Check again
                  </Button>
                }
              >
                Plug in a display, then check again.
              </EmptyState>
            )}
          </Panel>
        }
      >
        {(displays ?? []).map((row) => (
          <DisplayCard
            key={row.info.id}
            row={row}
            fans={fans}
            fansLoading={fansLoading}
            onEdit={onEdit}
          />
        ))}
      </LoadFrame>
      {prompt}
    </div>
  );
}
