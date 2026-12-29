"use client";

import { scrollFocus } from "@/lib/scrollFocus";
import { storeLocal } from "@/lib/storage";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type RefObject } from "react";
import { ArrowClockwise, ArrowCounterClockwise, CaretLeft, CopySimple, DotsThreeOutline, Eye, EyeSlash, FloppyDisk, ListChecks, Plus, Trash, WarningCircle, X } from "@phosphor-icons/react";
import { KeyLabel } from "@/components/AccessKeyRow";
import { Button, ButtonLink, IconButton, WaitMark } from "@/components/Button";
import { DismissFault, FaultNote } from "@/components/FaultNote";
import { Checkbox, TickGlyph } from "@/components/Checkbox";
import { Chip } from "@/components/Chip";
import { Popover } from "@/components/Popover";
import { NumberField, TextField } from "@/components/NumberField";
import { Panel, Field } from "@/components/Panel";
import { Segmented } from "@/components/Segmented";
import { Select } from "@/components/Select";
import { Slider } from "@/components/Slider";
import { Sparkline, Figure, peakOf } from "@/components/Readout";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { UnreadValue } from "@/components/UnreadValue";
import { usePageNarrow, usePageShort } from "@/components/MediaQuery";
import { useFocusTrap } from "@/components/useFocusTrap";
import { PageActions } from "@/shell/PageHeader";
import { LoadFrame } from "@/components/Loading";
import { FansShape } from "@/components/LoadShapes";
import { notify } from "@/components/Notify";
import { FanCurveEditor } from "@/views/FanCurveEditor";
import { FanBulkBar } from "@/views/FanBulk";
import { FAN_TEST_FINAL_WATCH_MESSAGE, FanTestPanel, JUDGING, fanTestDismissKey, isFanTestActive } from "@/views/fans/FanTestPanel";
import fanTestStyles from "@/views/fans/FanTestPanel.module.css";
import { TACH_ONLY_WHY, UNAVAILABLE_WHY, UNREAD_DUTY_WHY, canDrive, headerModeLabel, isHandedBack, isUnavailable, noDutyWhy, plainLabel } from "@/lib/fanBulk";
import { api } from "@/lib/endpoints";
import { allowFanTest } from "@/lib/host";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { writeFanMode } from "@/lib/fanWrites";
import { caught, toastText, type Failure } from "@/lib/errors";
import { CONFLICT_MESSAGE, removedMessage, staleWriteOf } from "@/lib/staleWrite";
import { canTakeEditorKey } from "@/lib/browserGuard";
import { stillGone } from "@/lib/undoDelete";
import { canRedo, canUndo, historyOf, record as recordStep, redo as redoStep, reset as resetStep, undo as undoStep, type History } from "@/lib/draftHistory";
import { FAST_POLL_MS, getSnap, refreshFans, refreshStatus, retryFans as retryFansNow, useSnap } from "@/lib/store";
import { baseFloor, CPU_IDLE_LIMIT_C, cpuLimitInIdleRange, hotRuleShortText, hotRuleText } from "@/lib/fan-rules";
import { clamp, fmtSeconds } from "@/lib/format";
import type { CurvePoint } from "@/proto/CurvePoint";
import type { FanHeaderStatus } from "@/proto/FanHeaderStatus";
import type { FanMode } from "@/proto/FanMode";
import type { FanProfile } from "@/proto/FanProfile";
import type { FansStatus } from "@/proto/FansStatus";
import type { FanTestAnswer } from "@/proto/FanTestAnswer";
import type { HotKind } from "@/proto/HotKind";
import type { HotLimits } from "@/proto/HotLimits";
import type { TempSource } from "@/proto/TempSource";
import type { TempReading } from "@/proto/TempReading";
import { FixLink } from "@/components/FixLink";
import { PageTitle } from "@/shell/PageHeader";
import { ErrorState } from "@/components/ErrorState";
import { Toggle } from "@/components/Toggle";
import { StaleNotice } from "@/components/StaleNotice";
import sheetS from "@/views/FansView.module.css";
import { useRovingList } from "@/lib/useRovingList";

const MAX_POINTS = 8;
const MIN_POINTS = 2;
/** How long a deleted profile's Undo offer stands (#473), as on the Effects page. */
const UNDO_MS = 8000;

function sourceKey(s: TempSource): string {
  return s.type === "board" ? `board:${s.name}` : s.type;
}

function sourceFromKey(k: string): TempSource {
  if (k.startsWith("board:")) return { type: "board", name: k.slice("board:".length) };
  return k === "gpu" ? { type: "gpu" } : { type: "cpu" };
}

/** The control mode as a state: a dot and a word, no border, so it never reads as a button. */
function ModeState({ header }: { header: FanHeaderStatus }) {
  return (
    <span className="mode-state" data-mode={header.mode.mode}>
      <span className="mode-dot" aria-hidden="true" />
      {headerModeLabel(header)}
    </span>
  );
}

/** The temperature a curve header reads, if its source reports one. */
function tempFor(mode: FanMode, temps: TempReading[]): number | null {
  if (mode.mode !== "curve") return null;
  const key = sourceKey(mode.source);
  const reading = temps.find((t) => sourceKey(t.source) === key);
  return reading?.celsius ?? null;
}

/** The duty a curve asks for at a temperature: the same evaluation the daemon does. */
function dutyFor(points: CurvePoint[], temp: number | null): number | null {
  if (temp === null || points.length === 0) return null;
  const sorted = [...points].sort((a, b) => a.temp_c - b.temp_c);
  const first = sorted[0];
  const last = sorted[sorted.length - 1];
  if (!first || !last) return null;
  if (temp <= first.temp_c) return first.percent;
  if (temp >= last.temp_c) return last.percent;
  for (let i = 1; i < sorted.length; i++) {
    const a = sorted[i - 1];
    const b = sorted[i];
    if (a && b && temp <= b.temp_c) {
      const f = b.temp_c === a.temp_c ? 0 : (temp - a.temp_c) / (b.temp_c - a.temp_c);
      return a.percent + (b.percent - a.percent) * f;
    }
  }
  return last.percent;
}

/** A temperature bar reads cool, warm or hot, and says so in colour only. */
function tempTone(c: number): string {
  if (c < 50) return "var(--a3)";
  if (c < 72) return "var(--warn)";
  return "var(--down)";
}

/** A header reading 0 RPM while its mode asks it to run (#741): stopped, not idle by choice. A
 *  header whose duty is not read, or that BIOS took back, has no mode asking it to run. */
function isStopped(header: FanHeaderStatus): boolean {
  return header.rpm === 0 && header.mode.mode !== "bios" && canDrive(header) && !header.on_bios;
}

function defaultCurve(floor: number): CurvePoint[] {
  return [
    { temp_c: 30, percent: Math.max(floor, 30) },
    { temp_c: 50, percent: Math.max(floor, 45) },
    { temp_c: 70, percent: Math.max(floor, 70) },
    { temp_c: 85, percent: 100 },
  ];
}

/**
 * The headers the editor last read, kept for this viewer, so a fan-service outage can still show the
 * machine. A viewer convenience only: nothing reads it back as state, and nothing writes to a fan from it.
 */
const KNOWN_HEADERS_KEY = "canvas-rgb.fan-headers";
type KnownHeader = { id: string; label: string; rpm: number | null; on_bios: boolean; read_only?: boolean };

function knownHeaders(fans: FansStatus): KnownHeader[] {
  return fans.headers.map((h) => ({ id: h.id, label: h.label, rpm: h.rpm ?? null, on_bios: h.on_bios, read_only: fans.read_only }));
}

function readKnownHeaders(): KnownHeader[] {
  try {
    const v: unknown = JSON.parse(window.localStorage.getItem(KNOWN_HEADERS_KEY) ?? "[]");
    return Array.isArray(v) ? (v as KnownHeader[]) : [];
  } catch {
    return [];
  }
}

function writeKnownHeaders(list: KnownHeader[]): void {
  try {
    storeLocal(KNOWN_HEADERS_KEY, JSON.stringify(list));
  } catch {
    // Storage can be blocked; the page still works without the memory.
  }
}

export function FansView() {
  const fans = useSnap((s) => s.fans);
  const fansError = useSnap((s) => s.fansError);
  const serviceDownMs = useSnap((s) => s.status?.service_down_ms ?? null);
  // #580: the daemon builds the note from the service's typed chip answer; an older service
  // sends no fault, so the page says nothing about a chip it never checked.
  const chipFault = useSnap((s) => s.status?.faults?.find((f) => f.kind === "fan_chip") ?? null);
  const [dismissingFault, setDismissingFault] = useState(false);
  const [dismissError, setDismissError] = useState<Failure | null>(null);
  const inPlace = useInlinePlace();
  // The line belongs to the note it was pressed on: it never waits for a later fault.
  if (dismissError && (!chipFault || chipFault.dismissed)) setDismissError(null);
  const dismissFault = async () => {
    if (!chipFault) return;
    setDismissingFault(true);
    setDismissError(null);
    try {
      await api.dismissFault(chipFault.key);
      await refreshStatus();
    } catch (e) {
      inPlace("The note was not dismissed:", e, () => setDismissError(caught(e)));
    } finally {
      setDismissingFault(false);
    }
  };
  const rpm = useSnap((s) => s.rpm);
  // A load that is in flight after a Try again: the frame shows its placeholder until it ends.
  const retrying = useSnap((s) => s.pending.includes("fans"));
  // The page's box, not the window: the editor sheet in the CSS switches on at 640 px of it.
  const narrow = usePageNarrow(640);
  const [picked, setSelectedId] = useState<string | null>(null);
  // The first header is the default selection until one is clicked. On a phone the list is the
  // page and the editor is a sheet a tap pushes over it, so nothing is selected until then.
  const selectedId = picked ?? (narrow ? null : fans?.headers[0]?.id ?? null);
  // The headers ticked for a change to several at once (#110), and the phone's select mode.
  const [ticked, setTicked] = useState<string[]>([]);
  const [selectMode, setSelectMode] = useState(false);
  const lastTick = useRef<string | null>(null);
  // The bulk bar is applying: the Select/Done key waits, so the run is not cut off from its report.
  const [bulkBusy, setBulkBusy] = useState(false);

  // Fan test panel state (#1173). Remembers an active test so a silent service mid-test shows the
  // warning instead of the generic error state.
  const [testIntroOpen, setTestIntroOpen] = useState(false);
  const [testBusy, setTestBusy] = useState(false);
  const [testError, setTestError] = useState<Failure | null>(null);
  const [dismissedTest, setDismissedTest] = useState<string | null>(null);
  const [seenActiveTest, setSeenActiveTest] = useState(false);
  const [silentDismissed, setSilentDismissed] = useState(false);
  const currentTest = fans?.test ?? null;
  const activeTest = isFanTestActive(currentTest);
  if (activeTest && !seenActiveTest) setSeenActiveTest(true);
  if (!activeTest && seenActiveTest && fansError === null) setSeenActiveTest(false);
  if (fansError === null && silentDismissed) setSilentDismissed(false);
  const testSilent = seenActiveTest && fansError !== null && !silentDismissed;
  const testKey = fanTestDismissKey(currentTest);
  const testPanelOpen =
    testSilent || testIntroOpen || activeTest || (currentTest !== null && testKey !== dismissedTest);

  const runTestAction = async (fn: () => Promise<unknown>) => {
    setTestBusy(true);
    setTestError(null);
    try {
      await fn();
      await refreshFans();
    } catch (e) {
      setTestError(caught(e));
    } finally {
      setTestBusy(false);
    }
  };
  const startFanTest = () =>
    runTestAction(async () => {
      await allowFanTest();
      await api.fanTest({ action: "start" });
      setTestIntroOpen(false);
      setDismissedTest(null);
    });
  const runNextFanTest = () => runTestAction(() => api.fanTest({ action: "run_next" }));
  const answerFanTest = (answer: FanTestAnswer) => runTestAction(() => api.fanTest({ action: "answer", answer }));
  const cancelFanTest = () =>
    runTestAction(async () => {
      await api.fanTest({ action: "cancel" });
      setTestIntroOpen(false);
    });
  const closeFanTest = () => {
    setTestIntroOpen(false);
    setTestError(null);
    if (testSilent) setSilentDismissed(true);
    if (testKey) setDismissedTest(testKey);
  };

  // The headers last read: from this session if there was one, else from the viewer's memory.
  const [saved] = useState<KnownHeader[]>(() => readKnownHeaders());
  const known: KnownHeader[] = fans ? knownHeaders(fans) : saved;
  useEffect(() => {
    if (fans) writeKnownHeaders(knownHeaders(fans));
  }, [fans]);

  // How long the service has been away, in words.
  const downFor = serviceDownMs === null ? "a moment" : fmtSeconds(serviceDownMs);

  // The "Try again" on the service-down state.
  const retryFans = async () => {
    await retryFansNow();
  };
  // The error sits in the frame the page loads into, so the page keeps its shape.
  const errorNode = fansError ? (
      <div className="stack">
        {/* One card says it: the title, how long, what keeps working, and the way to try again.
            The status strip says it in its own words; this page does not repeat the strip. */}
        <ErrorState
          message="The fan service is not answering"
          hint={`No answer for ${downFor}. Nothing here has confirmed what the fans are doing now.`}
          error={fansError}
          onRetry={() => void retryFans()}
          keys={<FixLink problem="fans_not_working" />}
        />
        {known.length > 0 && (
          <Panel title="Last reading">
            <ul className="known-headers" aria-label="Fan headers, last read">
              {known.map((h) => (
                <li key={h.id}>
                  <span>{h.label}</span>
                  <span className="fig">{h.rpm !== null ? `${h.rpm} RPM` : "no reading"}</span>
                  <span className="mute">{h.read_only ? "read only" : h.on_bios ? "on BIOS" : "not on BIOS"}</span>
                </li>
              ))}
            </ul>
          </Panel>
        )}
      </div>
  ) : null;

  const selected = fans ? (fans.headers.find((h) => h.id === selectedId) ?? (narrow ? null : fans.headers[0] ?? null)) : null;
  // On a phone the editor is a sheet over the list (#722). It is a dialog while it is up: the
  // keyboard goes into it, Tab stays inside, Escape closes it, and the card that opened it takes
  // the keyboard back. Its Back key is the same close, for a pointer.
  const sheetOpen = narrow && selected !== null;
  const sheet = useRef<HTMLDivElement>(null);
  const closeSheet = () => setSelectedId(null);
  useFocusTrap({ panelRef: sheet, onEscape: closeSheet, capture: false, enabled: sheetOpen });
  // The card that opened the sheet takes the keyboard back once the sheet is gone (the list is
  // inert until then, so the focus waits for the render that removes it). A tap leaves no focused
  // opener, so the view remembers which card the sheet was for.
  const sheetWasOpen = useRef(false);
  const sheetFor = useRef<string | null>(null);
  useEffect(() => {
    if (sheetOpen) {
      sheetWasOpen.current = true;
      sheetFor.current = selected?.id ?? null;
      return;
    }
    if (!sheetWasOpen.current) return;
    sheetWasOpen.current = false;
    const id = sheetFor.current;
    sheetFor.current = null;
    if (id) document.querySelector<HTMLElement>(`.fan-cards [data-header-id="${id}"]`)?.focus();
  }, [sheetOpen, selected?.id]);
  const headers = fans?.headers ?? [];
  const nameOfHeader = (id: string) => {
    const h = headers.find((x) => x.id === id);
    return h ? plainLabel(h.label) : id;
  };
  /**
   * The header rows are one Tab stop (#723): Tab enters the table once, ArrowUp and
   * ArrowDown move between rows, and looking around opens nothing in the editor. Each
   * row's tick box stays in the Tab order of its own, and Space on the row still ticks it.
   */
  const rowsRef = useRef<HTMLTableSectionElement | null>(null);
  const selectedAt = headers.findIndex((h) => h.id === selectedId);
  const roving = useRovingList({
    container: rowsRef,
    count: headers.length,
    axis: "vertical",
    active: selectedAt < 0 ? 0 : selectedAt,
  });
  const checked = headers.filter((h) => canDrive(h) && ticked.includes(h.id));
  // A board canvas-rgb only reads has nothing to set, one at a time or together.
  const drivable = fans?.read_only ? [] : headers.filter(canDrive);
  /** Ticks or unticks a header; with shift, every header between the last tick and this one. */
  const toggleTick = (id: string, shift = false) => {
    const h = headers.find((x) => x.id === id);
    if (!h || fans?.read_only || !canDrive(h)) return;
    const last = lastTick.current;
    const on = !ticked.includes(id);
    let ids = [id];
    if (shift && last) {
      const a = drivable.findIndex((x) => x.id === last);
      const b = drivable.findIndex((x) => x.id === id);
      if (a >= 0 && b >= 0) ids = drivable.slice(Math.min(a, b), Math.max(a, b) + 1).map((x) => x.id);
    }
    lastTick.current = id;
    setTicked((cur) => (on ? [...new Set([...cur, ...ids])] : cur.filter((x) => !ids.includes(x))));
  };
  // A header that leaves the list (a profile switch, a chip that stops reporting it) leaves the ticks.
  const idsKey = headers.map((h) => h.id).join("|");
  const [seenIds, setSeenIds] = useState(idsKey);
  if (seenIds !== idsKey) {
    setSeenIds(idsKey);
    const live = new Set(idsKey.split("|"));
    setTicked((cur) => (cur.every((id) => live.has(id)) ? cur : cur.filter((id) => live.has(id))));
  }
  const allTicked = drivable.length > 0 && checked.length === drivable.length;
  const clearTicks = () => {
    setTicked([]);
    lastTick.current = null;
  };
  // A refresh that failed after the readings were read does not take the page away: the numbers
  // stay and the page says they may be old.
  const stale = fans !== null && fansError !== null;

  return (
    <div className="rd-page rd-fans">
      <PageTitle
        title="Fans"
        context={
          fans ? (
            <>
              {fans.chip ?? "No chip"} · never below <AnimatedNumber value={Math.min(100, fans.floor_percent)} />%
            </>
          ) : undefined
        }
      />
      {/* A stale read keeps the last values on screen (#576 K1), so the header blocks stay with
          them and nothing below moves; only a failed first load (no fans yet) has none. */}
      {/* R3: when the strip cannot hold the context, the same chip line is the first line of the
          body. CSS shows one copy: the strip decides from its own content box. */}
      {fans && (
        <p className="bar-context-mirror fig">
          {fans.chip ?? "No chip"} · never below <AnimatedNumber value={Math.min(100, fans.floor_percent)} />%
        </p>
      )}
      {chipFault && !chipFault.dismissed && (
        <FaultNote
          parts={chipFault}
          action={<DismissFault busy={dismissingFault} onDismiss={() => void dismissFault()} />}
        >
          <ButtonLink href="/help/#checklist" size="sm" variant="ghost">
            Why isn&apos;t my device here?
          </ButtonLink>
        </FaultNote>
      )}
      {dismissError && (
        <ErrorState compact error={dismissError} context="The note was not dismissed:" next="Press Dismiss again." />
      )}
      {fans && <FanProfileActions fans={fans} />}

      <StaleNotice
        area="fans"
        message="The fan readings may be out of date."
        error={stale && !testSilent ? fansError : null}
        everyMs={FAST_POLL_MS}
        onRetry={() => void retryFans()}
      />

      {/* One note for a board canvas-rgb only reads, with the daemon's reason once (#1085). */}
      {fans?.read_only === true && (
        <p className="mute" data-slot="fan-readonly-reason" role="status">
          {fans.headers.find((h) => h.override_reason)?.override_reason ??
            "canvas-rgb only reads this board's fans."}
        </p>
      )}

      {testSilent ? (
        <div className="stack fan-test-pane">
          <FanTestPanel
            test={currentTest}
            nameOf={nameOfHeader}
            silent
            busy={testBusy}
            error={testError}
            onStart={() => void startFanTest()}
            onRunNext={() => void runNextFanTest()}
            onAnswer={(a) => void answerFanTest(a)}
            onCancel={() => void cancelFanTest()}
            onRetry={() => void retryFans()}
            onClose={closeFanTest}
          />
          {fans && <FanLiveCards headers={fans.headers} rpm={rpm} title="Last reading" />}
        </div>
      ) : (
      <LoadFrame
        className="stack fan-test-pane"
        state={retrying ? "loading" : fansError && fans === null ? "error" : fans ? "ready" : "loading"}
        shape={<FansShape />}
        label="Reading the fans"
        error={errorNode}
      >
      {fans && testPanelOpen ? (
        <div className="stack">
          <FanTestPanel
            test={currentTest}
            nameOf={nameOfHeader}
            silent={false}
            busy={testBusy}
            error={testError}
            onStart={() => void startFanTest()}
            onRunNext={() => void runNextFanTest()}
            onAnswer={(a) => void answerFanTest(a)}
            onCancel={() => void cancelFanTest()}
            onClose={closeFanTest}
          />
          {currentTest && JUDGING.has(currentTest.phase) && currentTest.message !== FAN_TEST_FINAL_WATCH_MESSAGE ? (
            <Panel title="Live fan speeds">
              <p className="mute">Hidden until you answer, so you go by what you hear and see in your PC.</p>
            </Panel>
          ) : (
            <FanLiveCards headers={fans.headers} rpm={rpm} title="Live fan speeds" />
          )}
        </div>
      ) : fans && (
      <div className="rd-fans-grid">
        <div className="rd-fans-left" inert={sheetOpen || undefined}>
          <Panel title="Temperatures">
            {fans.temps.length === 0 && (
              <p className="mute">
                No temperatures are being read, so curves have nothing to follow. Check the fan connection, or{" "}
                <ButtonLink href="/help/" size="sm" variant="ghost">
                  open Help
                </ButtonLink>
                .
              </p>
            )}
            <div className="rd-temp-row">
              {fans.temps.map((t) => {
                const c = t.celsius;
                return (
                  <div className="temp-cell" key={sourceKey(t.source)}>
                    <span className="one-line">{t.label}</span>
                    <span className="meter" aria-hidden="true" data-unread={c === null ? "true" : undefined}>
                      {c !== null && (
                        <span
                          className="meter-fill"
                          style={
                            {
                              "--p": clamp((c - 20) / 80, 0, 1),
                              "--tone": tempTone(c),
                            } as CSSProperties
                          }
                        />
                      )}
                    </span>
                    <span className="fig">
                      {c === null ? (
                        <UnreadValue label={`${t.label} temperature`} words="not read" />
                      ) : (
                        <>
                          <AnimatedNumber value={c} decimals={1} /> °C
                        </>
                      )}
                    </span>
                  </div>
                );
              })}
            </div>
          </Panel>
          <Panel
            title="Headers"
            className="rd-headers"
            actions={
              <div className="row-wrap">
                {fans.can_test && !testPanelOpen && (
                  <Button size="sm" onClick={() => setTestIntroOpen(true)}>
                    Test my fans
                  </Button>
                )}
                {narrow && (
                  <Button
                    size="sm"
                    variant={selectMode ? "primary" : "default"}
                    icon={<ListChecks size={14} />}
                    aria-pressed={selectMode}
                    disabled={bulkBusy || drivable.length === 0}
                    className="fan-select-key"
                    onClick={() => {
                      if (selectMode) clearTicks();
                      setSelectMode(!selectMode);
                    }}
                  >
                    {selectMode ? "Done" : "Select"}
                  </Button>
                )}
              </div>
            }
          >
          <GraphicsWithoutBoard fans={fans} />
          {headers.length === 0 ? (
            <p className="mute">No fan headers are reported, so there is nothing to set here.</p>
          ) : narrow ? (
            <div className="fan-cards">
              {headers.map((h) => (
                <FanCard
                  key={h.id}
                  header={h}
                  selected={selected?.id === h.id}
                  history={rpm[h.id] ?? []}
                  selectMode={selectMode}
                  checked={ticked.includes(h.id)}
                  onSelect={() => (selectMode ? toggleTick(h.id) : setSelectedId(h.id))}
                />
              ))}
            </div>
          ) : (
            <div className="table-scroll">
              <table className="fan-table">
                <thead>
                  <tr>
                    <th scope="col" className="tick-col">
                      <Checkbox
                        label="Select every header that can be set"
                        checked={allTicked}
                        mixed={checked.length > 0 && !allTicked}
                        blocked={drivable.length === 0}
                        onToggle={() => setTicked(allTicked ? [] : drivable.map((h) => h.id))}
                      />
                    </th>
                    <th scope="col" className="name-col">Header</th>
                    <th scope="col" className="num-col">RPM</th>
                    <th scope="col">Duty</th>
                    <th scope="col">Mode</th>
                    <th scope="col" className="rd-history hist-head">Last 60 s</th>
                  </tr>
                </thead>
                <tbody ref={rowsRef} onKeyDown={roving.onKeyDown}>
                  {headers.map((h) => (
                    <FanRow
                      key={h.id}
                      header={h}
                      selected={selected?.id === h.id}
                      history={rpm[h.id] ?? []}
                      checked={ticked.includes(h.id)}
                      onTick={(shift) => toggleTick(h.id, shift)}
                      onSelect={() => setSelectedId(h.id)}
                    />
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {/* Under the list: the bar grows when a header is ticked, and the rows above stay put. */}
          {headers.length > 0 && !fans.read_only && (!narrow || selectMode) && (
            <FanBulkBar
              fans={fans}
              checked={checked}
              focusedId={selected?.id ?? null}
              onClear={clearTicks}
              onBusy={setBulkBusy}
              write={writeFanMode}
            />
          )}
          </Panel>
        </div>

        {selected && (
          <div className="rd-fans-right" ref={sheet}>
            {narrow && (
              <div className={sheetS.head}>
                <Button variant="ghost" size="sm" icon={<CaretLeft size={16} aria-hidden="true" />} onClick={closeSheet}>
                  Back to headers
                </Button>
              </div>
            )}
            {/* One live node for the whole editor, outside the keyed HeaderEditor: it is the same
                element across a mode switch, so a reason that is there stays said once. The editor
                is keyed on the header and the profile only (#295): a polled mode never remounts it,
                because a remount throws away the mode and the points being edited. */}
            <span className="sr-only" aria-live="polite" data-slot="fan-status-announce">
              {reasonKindOf(selected, fans.read_only === true)}
            </span>
            <HeaderEditor
              key={`${selected.id}|${fans.active_profile}`}
              header={selected}
              fans={fans}
            />
          </div>
        )}
      </div>
      )}
      </LoadFrame>
      )}
    </div>
  );
}

/** Whether the graphics card's fans are the only ones read: no motherboard fan chip. */
function graphicsFansOnly(fans: FansStatus): boolean {
  return fans.headers.length > 0 && fans.headers.every((h) => h.id.startsWith("gpu_fan"));
}

/**
 * The advanced setting of #925, shown only when the graphics card's fans are the only ones read:
 * no motherboard fan chip. The service decides what it allows.
 */
function GraphicsWithoutBoard({ fans }: { fans: FansStatus }) {
  const [sending, setSending] = useState(false);
  const [err, setErr] = useState<Failure | null>(null);
  if (!graphicsFansOnly(fans)) return null;
  const send = async (enabled: boolean) => {
    setSending(true);
    setErr(null);
    try {
      await api.putGpuFansWithoutBoard({ enabled });
    } catch (e) {
      setErr(caught(e));
    }
    // Read also after a failure: off can be saved while a fan has not confirmed yet.
    await refreshFans();
    setSending(false);
  };
  return (
    <div className="stack" style={{ gap: "var(--s15)", marginBottom: "var(--s3)" }} data-slot="fan-gpu-without-board">
      <span style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--s2)" }}>
        <span>Advanced: graphics fans without a motherboard chip</span>
        <Toggle
          label="Control graphics fans without a motherboard fan chip"
          checked={fans.gpu_fans_without_board}
          disabled={sending}
          onChange={(next) => void send(next)}
        />
      </span>
      <p className="mute">
        Lets canvas-rgb set your graphics card&apos;s fan speeds with no motherboard fan chip; the card still slows
        itself down or shuts off if it overheats.
      </p>
      {err && <ErrorState compact error={err} next="Press the switch again to retry." />}
    </div>
  );
}

function FanRow({
  header,
  selected,
  history,
  checked,
  onTick,
  onSelect,
}: {
  header: FanHeaderStatus;
  selected: boolean;
  history: (number | null)[];
  checked: boolean;
  onTick: (shift: boolean) => void;
  onSelect: () => void;
}) {
  const peak = peakOf(history, 2000);
  const duty = header.pwm_percent;
  const unavailable = isUnavailable(header);
  // A header whose label the daemon marks "(tach only)" cannot report a duty at all. Any other
  // header with no duty was not read (#279): the page must not call that "tach only".
  const tachOnly = plainLabel(header.label) !== header.label;
  const unreadDuty = !unavailable && duty === null && !tachOnly;
  const tach = !unavailable && duty === null && tachOnly;
  const readOnly = useSnap((s) => s.fans?.read_only === true);
  const blocked = readOnly || !canDrive(header);
  return (
    <tr
      aria-selected={selected}
      className={unavailable ? "fan-unavailable" : undefined}
      data-roving-item=""
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return;
        // Enter opens the header in the editor; Space ticks it for a change to several.
        if (e.key === "Enter") {
          e.preventDefault();
          onSelect();
        }
        if (e.key === " ") {
          e.preventDefault();
          onTick(e.shiftKey);
        }
      }}
    >
      <td className="tick-col">
        <Checkbox
          label={
            unavailable
              ? `${header.label}: not on this board, cannot be selected`
              : tach
                ? `${header.label}: no control, cannot be selected`
                : unreadDuty
                  ? `${header.label}: duty not read, cannot be selected`
                  : `Select ${header.label}`
          }
          checked={checked}
          blocked={blocked}
          title={readOnly ? "This board's fans can only be read." : unavailable ? UNAVAILABLE_WHY : tach ? TACH_ONLY_WHY : unreadDuty ? UNREAD_DUTY_WHY : undefined}
          onToggle={onTick}
        />
      </td>
      <td className="name-col">
        {/* The name and its chips wrap as items, and the reason stands on its own line under
            them, inside the cell: the cell never widens the table past its pane (#114). */}
        <div className="fan-name-cell">
          <span className="fig" style={{ fontWeight: 600 }}>{plainLabel(header.label)}</span>
          {unavailable && <Chip className="rd-hdr-chip">Not on this board</Chip>}
          {!unavailable && duty === null && (
            <Chip className="rd-hdr-chip">{tachOnly ? "no control" : "duty not read"}</Chip>
          )}
          {isStopped(header) && <Chip className="rd-hdr-chip">Stopped</Chip>}
          <Handoff header={header} ticked={checked} />
        </div>
      </td>
      <td className="num-col">
        <span className="rpm-big">
          {header.rpm === null ? <UnreadValue label="RPM" words="speed not read" /> : <AnimatedNumber value={header.rpm} />}
        </span>
      </td>
      <td>
        <span className="duty-cell">
          <span className="meter" aria-hidden="true" data-unread={duty === null ? "true" : undefined}>
            {duty !== null && (
              <span
                className="meter-fill"
                style={{ "--p": clamp(duty / 100, 0, 1), "--tone": "var(--a3)" } as CSSProperties}
              />
            )}
          </span>
          <span className="fig">
            {duty === null ? <UnreadValue label="Duty" /> : <><AnimatedNumber value={duty} />%</>}
          </span>
        </span>
      </td>
      <td>
        <ModeState header={header} />
      </td>
      <td className="rd-history">
        <div className="row-wrap" style={{ flexWrap: "nowrap" }}>
          <Sparkline values={history} max={peak} label={`${header.label} RPM over the last 60 seconds`} />
        </div>
      </td>
    </tr>
  );
}

/**
 * The one place a header's state is said. The mode chip says what was asked for. When the chip
 * is doing something else, the daemon has handed the header back, and that is said here, with
 * the reason.
 */
function Handoff({ header, ticked }: { header: FanHeaderStatus; ticked?: boolean }) {
  // A board canvas-rgb only reads never took the header, so it handed nothing back (#1085). The
  // page says that once, above the table; it is not repeated on all eleven rows.
  const readOnly = useSnap((s) => s.fans?.read_only === true);
  if (readOnly || !isHandedBack(header)) return null;
  return (
    <>
      {/* A handed-back header can be ticked, and a bulk apply leaves it as it is: the row says so. */}
      <span className="fan-handoff">{ticked ? "Handed back to BIOS, skipped when applied" : "Handed back to BIOS"}</span>
      {header.override_reason && <span className="fan-reason">{header.override_reason}</span>}
    </>
  );
}

/** The same header as a card, for phone width: every column readable, no sideways scroll. */
function FanCard({
  header,
  selected,
  history,
  selectMode,
  checked,
  onSelect,
}: {
  header: FanHeaderStatus;
  selected: boolean;
  history: (number | null)[];
  selectMode: boolean;
  checked: boolean;
  onSelect: () => void;
}) {
  const peak = peakOf(history, 2000);
  const duty = header.pwm_percent;
  const unavailable = isUnavailable(header);
  const tachOnly = plainLabel(header.label) !== header.label;
  const unreadDuty = !unavailable && duty === null && !tachOnly;
  const tach = !unavailable && duty === null && tachOnly;
  const readOnly = useSnap((s) => s.fans?.read_only === true);
  const blocked = readOnly || !canDrive(header);
  // In select mode a card is a tick box: a tap ticks it, and a header that cannot be set says why it cannot be.
  const pick = selectMode
    ? ({ role: "checkbox", "aria-checked": checked, "aria-disabled": blocked || undefined } as const)
    : {};
  return (
    <button
      type="button"
      className={unavailable ? "fan-card fan-unavailable" : "fan-card"}
      data-header-id={header.id}
      data-selected={(selectMode ? checked : selected) ? "true" : "false"}
      {...pick}
      onClick={() => {
        if (!selectMode || !blocked) onSelect();
      }}
    >
      {selectMode && (
        <TickGlyph checked={checked} />
      )}
      <span className="fan-card-head">
        <span className="fig fan-card-name">{header.label}</span>
        <ModeState header={header} />
        {selected && !selectMode && <span className="fan-card-editing">Editing</span>}
        {unavailable && (
          <span className="fan-card-editing">{selectMode ? "Not on this board, cannot be set" : "Not on this board"}</span>
        )}
        {selectMode && tach && <span className="fan-card-editing">No control, cannot be set</span>}
        {selectMode && unreadDuty && <span className="fan-card-editing">Duty not read, cannot be set</span>}
        {isStopped(header) && <span className="fan-card-editing">Stopped</span>}
        <Handoff header={header} ticked={selectMode && checked} />
      </span>
      <span className="fan-card-readouts">
        <span className="fan-card-rpm">
          {header.rpm === null ? <UnreadValue label="RPM" words="speed not read" /> : <AnimatedNumber value={header.rpm} />}
          {/* "speed not read" already says what is missing: no unit beside the words. */}
          {header.rpm !== null && <span className="unit">RPM</span>}
        </span>
        <span className="meter" aria-hidden="true" data-unread={duty === null ? "true" : undefined}>
          {duty !== null && (
            <span
              className="meter-fill"
              style={{ "--p": clamp(duty / 100, 0, 1), "--tone": "var(--a3)" } as CSSProperties}
            />
          )}
        </span>
        <span className="fig">
          {duty === null ? <UnreadValue label="Duty" /> : <><AnimatedNumber value={duty} />%</>}
        </span>
      </span>
      <span className="fan-card-spark">
        <Sparkline values={history} max={peak} label={`${header.label} RPM over the last 60 seconds`} />
      </span>
    </button>
  );
}

/**
 * Read-only fan speed cards shown beneath the fan test panel (#1173). Never marks any fan as the
 * active or blind round, and stays away while the person has to judge (`JUDGING`).
 */
function FanLiveCards({
  headers,
  rpm,
  title,
}: {
  headers: FanHeaderStatus[];
  rpm: Record<string, (number | null)[]>;
  title: string;
}) {
  if (headers.length === 0) return null;
  return (
    <Panel title={title}>
      <div className={fanTestStyles.liveGrid} data-slot="fan-test-live-cards" aria-label={title}>
        {headers.map((h) => {
          const history = rpm[h.id] ?? [];
          const peak = peakOf(history, 2000);
          const duty = h.pwm_percent;
          const unavailable = isUnavailable(h);
          return (
            <div key={h.id} className={unavailable ? "fan-card fan-unavailable" : "fan-card"}>
              <span className="fan-card-head">
                <span className="fig fan-card-name">{plainLabel(h.label)}</span>
                <ModeState header={h} />
              </span>
              <span className="fan-card-readouts">
                <span className="fan-card-rpm">
                  {h.rpm === null ? (
                    <UnreadValue label="RPM" words="speed not read" />
                  ) : (
                    <AnimatedNumber value={h.rpm} />
                  )}
                  {h.rpm !== null && <span className="unit">RPM</span>}
                </span>
                <span className="meter" aria-hidden="true" data-unread={duty === null ? "true" : undefined}>
                  {duty !== null && (
                    <span
                      className="meter-fill"
                      style={{ "--p": clamp(duty / 100, 0, 1), "--tone": "var(--a3)" } as CSSProperties}
                    />
                  )}
                </span>
                <span className="fig">
                  {duty === null ? <UnreadValue label="Duty" /> : <><AnimatedNumber value={duty} />%</>}
                </span>
              </span>
              <span className="fan-card-spark">
                <Sparkline values={history} max={peak} label={`${h.label} RPM over the last 60 seconds`} />
              </span>
            </div>
          );
        })}
      </div>
    </Panel>
  );
}

/**
 * The fan profiles, in the strip: the profile that is on, the key that saves it and the menu
 * that holds the rest (duplicate, rename, delete). They sit beside the page's name, so the
 * profile that is on is never more than a glance away (R4).
 */
function FanProfileActions({ fans }: { fans: FansStatus }) {
  const [err, setErr] = useState<Failure | null>(null);
  // The Save key's own refusal (#721), by the profile it was for. `err` is drawn only inside the
  // profiles popover, which is shut when Save is pressed, so a refused save used to say nothing;
  // this stands on the page under the strip, where the key is. The popover keeps its copy.
  const [saveErr, setSaveErr] = useState<string | null>(null);
  const savePlace = useInlinePlace();
  // The profile and headers as they stood at the last save that landed (#736): "Saved" beside
  // the keys is shown only while the page still holds exactly that, so the next change clears it.
  const [savedSnapshot, setSavedSnapshot] = useState<string | null>(null);
  // The profile whose delete is waiting for an inline confirm.
  const [confirming, setConfirming] = useState<string | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  /** A refused profile switch stays beside the profile keys, with the profiles menu shut. */
  const [switchErr, setSwitchErr] = useState<{ target: string; error: Failure } | null>(null);
  const moreRef = useRef<HTMLSpanElement>(null);
  /**
   * The `rev` each profile this window saved is at (#473). The fans status also carries each
   * profile's revision as the service held it when the headers on screen were read; a Save names
   * the newer of the two (revisions only go up), so a poll that lags this window's own save never
   * makes it refuse itself, and a profile this window has never saved still names the revision of
   * the headers it shows. A service older than #473 sends no revisions: then the first save names
   * none and checks nothing.
   */
  const revs = useRef(new Map<string, number>());

  const current = (): Record<string, FanMode> =>
    Object.fromEntries(fans.headers.map((h) => [h.id, h.mode]));
  // With no header reported (no chip found, or neither a board chip nor a graphics card answers)
  // there is nothing the page can save, so Save stays off instead of answering "Saved" for nothing.
  const noHeaders = fans.headers.length === 0;

  /**
   * The active profile's headers for a copy under another name (Duplicate, Rename): the modes on
   * screen over the saved entries, which also hold the headers the chip does not report now. The
   * service only keeps those for a save under the same name, so a copy has to carry them (#910).
   */
  const everyHeader = async (): Promise<Record<string, FanMode>> => ({
    ...((await api.savedFanProfile(fans.active_profile)).headers as Record<string, FanMode>),
    ...current(),
  });

  const snapshotOf = (): string => `${fans.active_profile}\n${JSON.stringify(current())}`;
  const isSaved = savedSnapshot !== null && savedSnapshot === snapshotOf();

  /** The revision a save of `name` names: the newer of the status's and this window's last save. */
  const revFor = (name: string): number | undefined => {
    const known = [fans.profile_revs?.[name], revs.current.get(name)].filter((r): r is number => r !== undefined);
    return known.length > 0 ? Math.max(...known) : undefined;
  };

  const remember = (saved: FanProfile) => {
    if (saved.rev !== undefined) revs.current.set(saved.name, saved.rev);
  };

  /**
   * The Save key: the headers that are live now, written under the active profile's name. A
   * profile another window saved first is refused (#473); the daemon's copy becomes the base the
   * next Save names, and the headers on screen, which are this window's, are left alone.
   */
  const saveProfile = async () => {
    if (noHeaders) return;
    const name = fans.active_profile;
    setErr(null);
    setSaveErr(null);
    setSwitchErr(null);
    try {
      const saved = await api.putFanProfile(name, { name, headers: current() }, revFor(name));
      remember(saved);
      await refreshFans();
      setSavedSnapshot(snapshotOf());
    } catch (e) {
      const stale = staleWriteOf<FanProfile>(e);
      if (!stale) {
        setErr(caught(e));
        setSaveErr(`${name} was not saved. Nothing on this page changed.`);
        return;
      }
      if (stale.current?.rev !== undefined) revs.current.set(name, stale.current.rev);
      else revs.current.delete(name);
      const said = stale.current
        ? `${name} was not saved: ${CONFLICT_MESSAGE.toLowerCase()}. Press Save to save yours over it.`
        : `${name} was not saved: ${removedMessage("fan profile").toLowerCase()}. Press Save to make it again.`;
      savePlace(undefined, said, () => setSaveErr(said));
      await refreshFans();
    }
  };

  const run = async (fn: () => Promise<unknown>, done?: string) => {
    setErr(null);
    setSwitchErr(null);
    // Any other profile action changes what the page shows, so the Save key's refusal no longer
    // describes it: the line goes with the state it was about.
    setSaveErr(null);
    try {
      await fn();
      await refreshFans();
      // Only a message that the page cannot show is said here: the profile the reader picks is
      // on the keys, the copy is in the list and the deleted one is gone from it.
      if (done) notify(done);
    } catch (e) {
      setErr(caught(e));
    }
  };

  const nextName = (base: string): string => {
    let name = `${base} copy`;
    let n = 2;
    while (fans.profiles.includes(name)) name = `${base} copy ${n++}`;
    return name;
  };

  /**
   * Switches the active fan profile. A refusal is said beside the profile keys themselves, where
   * the person pressed, and never hidden inside the shut profiles menu.
   */
  const switchProfile = async (p: string) => {
    setSwitchErr(null);
    setErr(null);
    setSaveErr(null);
    try {
      await api.switchFanProfile(p);
      await refreshFans();
    } catch (e) {
      setSwitchErr({ target: p, error: caught(e) });
    }
  };

  return (
    <>
    <PageActions>
      <span className="rd-profile-segments">
        <Segmented
          label="The fan profile"
          value={fans.active_profile}
          options={fans.profiles.map((p) => ({ value: p, label: p }))}
          onChange={(p) => void switchProfile(p)}
        />
      </span>
      {/* The switch becomes a dropdown when the strip is short; the active value stays visible. */}
      <span className="rd-profile-dropdown">
        <Select
          label="Fan profile"
          nameIncludesValue
          value={fans.active_profile}
          options={fans.profiles.map((p) => ({ value: p, label: p }))}
          onChange={(p) => void switchProfile(p)}
        />
      </span>
      <Button
        data-bar-primary=""
        variant="primary"
        size="sm"
        icon={<FloppyDisk size={14} />}
        aria-label={`Save ${fans.active_profile}`}
        disabled={noHeaders}
        title={noHeaders ? "No fan headers are reported, so there is nothing to save." : undefined}
        onClick={() => void saveProfile()}
      >
        {/* "Save" says what the key does; the profile selected beside it says which one. */}
        <span className="rd-btn-text" data-short="Save">Save</span>
      </Button>
      {/* The persistent word beside the keys it confirms (#736): reserved room either way, so
          appearing and clearing move nothing, and it holds until the next change. */}
      <span className={sheetS.saved} role="status">
        {isSaved ? "Saved" : ""}
      </span>
      <span ref={moreRef} className="row-wrap">
        <IconButton
          label="The fan profiles"
          size="sm"
          icon={<DotsThreeOutline size={16} />}
          onClick={() => setMoreOpen((o) => !o)}
        />
      </span>
      <Popover
        anchor={moreRef}
        open={moreOpen}
        onClose={() => setMoreOpen(false)}
        label="The fan profiles"
      >
        <div className="stack" style={{ gap: "var(--s3)" }}>
          <Button
            size="sm"
            icon={<CopySimple size={14} />}
            onClick={() =>
              void run(async () => {
                const name = nextName(fans.active_profile);
                await api.putFanProfile(name, { name, headers: await everyHeader() });
              })
            }
          >
            Duplicate
          </Button>
          <Field label="Rename">
            <TextField
              label="New profile name"
              placeholder="New name"
              value=""
              onCommit={(name) => {
                const old = fans.active_profile;
                const renamedTo = name.trim();
                if (!renamedTo || renamedTo === old) return;
                // Issue #910: a name another profile already has is refused before anything is
                // sent, so both profiles stay. The daemon refuses it too (#473 row 4).
                if (fans.profiles.includes(renamedTo)) {
                  setSaveErr(null);
                  setErr(`${renamedTo} is already a fan profile. Pick another name.`);
                  return;
                }
                // #473 row 4: one rename call, whole or nothing. The active profile stays
                // active under its new name and the headers the chip does not report now stay
                // in it, because the daemon renames the profile the service holds.
                void run(async () => {
                  try {
                    const saved = await api.renameFanProfile(old, renamedTo, revFor(old));
                    remember(saved);
                    revs.current.delete(old);
                  } catch (e) {
                    const stale = staleWriteOf<FanProfile>(e);
                    if (stale) {
                      if (stale.current?.rev !== undefined) revs.current.set(old, stale.current.rev);
                      else revs.current.delete(old);
                      throw new Error(stale.current ? CONFLICT_MESSAGE : removedMessage("fan profile"));
                    }
                    throw e;
                  }
                });
              }}
            />
          </Field>
          {confirming ? (
            <div className="confirm slide-in" role="alert">
              <span>
                Delete <span className="fig" style={{ color: "var(--ink)" }}>{confirming}</span>? Its saved
                headers are removed.
              </span>
              <div className="row-wrap" style={{ marginLeft: "auto" }}>
                <Button
                  size="sm"
                  variant="danger"
                  data-access-key="d"
                  aria-keyshortcuts="Alt+D"
                  onClick={() =>
                    void run(async () => {
                      const name = confirming;
                      // The profile as saved, read before the delete: Undo puts exactly this
                      // back (#473). A read that fails stops the delete, and `run` says why.
                      const held = await api.savedFanProfile(name);
                      await api.deleteFanProfile(name);
                      revs.current.delete(name);
                      setConfirming(null);
                      let used = false;
                      const putBack = async () => {
                        if (used) return;
                        used = true;
                        try {
                          await stillGone(() => api.savedFanProfile(name), name);
                          remember(await api.putFanProfile(name, held));
                          await refreshFans();
                        } catch (e) {
                          used = false;
                          throw e;
                        }
                      };
                      notify(`Deleted ${name}`, "info", {
                        label: "Undo",
                        onClick: () => void putBack().catch((e: unknown) => notify(toastText(e), "down")),
                      }, { lifeMs: UNDO_MS });
                    })
                  }
                >
                  <KeyLabel text="Delete" letter="d" />
                </Button>
                <Button size="sm" variant="ghost" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={() => setConfirming(null)}>
                  <KeyLabel text="Cancel" letter="c" />
                </Button>
              </div>
            </div>
          ) : (
            fans.profiles
              .filter((p) => p !== fans.active_profile)
              .map((p) => (
                <div key={p} className="row-wrap" style={{ justifyContent: "space-between" }}>
                  <span>{p}</span>
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<Trash size={14} />}
                    aria-label={`Delete profile ${p}`}
                    onClick={() => setConfirming(p)}
                  >
                    Delete
                  </Button>
                </div>
              ))
          )}
          {err && <ErrorState error={err} />}
        </div>
      </Popover>
    </PageActions>
    {switchErr && (
      <ErrorState
        compact
        className="fan-save-error"
        context={`Could not switch to ${switchErr.target}:`}
        error={switchErr.error}
      />
    )}
    {/* The Save key's refusal stands where the key is, under the strip, and stays until the next
        save clears it. The card carries the caught error (`err`), so the reason is visible here
        and not only in the popover's copy (#927, A-147). */}
    {saveErr && (
      <ErrorState className="fan-save-error" message={saveErr} error={err ?? undefined} />
    )}
    </>
  );
}


/** The one sentence a screen reader hears for a header's reason: it names the KIND, never the live value. */
function reasonKindOf(header: FanHeaderStatus, readOnly: boolean): string {
  if (!header.override_reason) return "";
  if (readOnly) return `canvas-rgb only reads ${header.label}`;
  const handedBack = header.on_bios && header.mode.mode !== "bios";
  return handedBack
    ? `${header.label}: canvas-rgb handed this header back to BIOS`
    : `canvas-rgb is overriding ${header.label}`;
}

/**
 * The reason box: two lines, whole text behind a More key when it is cut. Open, the box lies over
 * what is below it and does not push it (the region keeps its height), so reading the rest moves
 * nothing. With no reason it says what is in charge, in the same box.
 */
function StatusReason({ text, warn, quiet }: { text: string | null; warn: boolean; quiet: string }) {
  const region = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const textRef = useRef<HTMLSpanElement>(null);
  const [clamped, setClamped] = useState(false);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    const el = textRef.current;
    if (!el) return;
    const measure = () => {
      if (!open) setClamped(el.scrollHeight > el.clientHeight + 1);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [text, open]);
  // Open, the box closes on a press outside it, on Escape anywhere, and when focus leaves it.
  useLayoutEffect(() => {
    if (!open) return;
    const press = (e: PointerEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setOpen(false);
      // The key was used here: the phone sheet around the box (a bubble trap) must not also close
      // on it (#722). One Escape, one layer.
      e.preventDefault();
    };
    document.addEventListener("pointerdown", press, true);
    // Capture: the box closes on Escape anywhere, as its comment says, and a number field under it
    // keeps its own Escape (a typed value goes back) without the key reaching this listener late.
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("pointerdown", press, true);
      document.removeEventListener("keydown", key, true);
    };
  }, [open]);
  const shown = open && text !== null;
  return (
    // The region is the stable element: it takes focus when the key that had it goes away.
    <div className="fan-status-reason" data-slot="fan-status-reason" ref={region} tabIndex={-1}>
      {text ? (
        <div
          ref={box}
          className={`rule${warn ? " rule-warn" : ""} fan-status-box${shown ? " is-open" : ""}`}
          onBlur={(e) => {
            if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget as Node)) setOpen(false);
          }}
        >
          <span className="fan-status-text" ref={textRef}>
            {text}
          </span>
          {(clamped || shown) && (
            <MoreKey open={shown} onToggle={() => setOpen(!shown)} fallback={region} />
          )}
        </div>
      ) : (
        <p className="fan-status-quiet mute">{quiet}</p>
      )}
    </div>
  );
}

/** The More / Less key. If it goes away with focus on it, focus moves to a stable element first. */
function MoreKey({ open, onToggle, fallback }: { open: boolean; onToggle: () => void; fallback: RefObject<HTMLElement | null> }) {
  const ref = useRef<HTMLSpanElement>(null);
  useLayoutEffect(
    () => () => {
      if (ref.current?.contains(document.activeElement)) fallback.current?.focus();
    },
    [fallback],
  );
  return (
    <span className="fan-status-more" ref={ref}>
      <Button size="sm" variant="ghost" aria-expanded={open} onClick={onToggle}>
        {open ? "Less" : "More"}
      </Button>
    </span>
  );
}

const BACK_TO_BIOS = "Gives this fan back to BIOS.";

/**
 * Issue #146: the owner's word on whether a header is on this board. A header the board does
 * not route can be shown anyway; a header on the board can be taken off it. While the word is
 * there, the way back to the board list stands beside it.
 *
 * The key is a ghost button, so it reads as an aside of the header and not as a second mode
 * control. A refusal is said next to the key, in the panel's own error colour.
 */
function HeaderAvailability({ header }: { header: FanHeaderStatus }) {
  // Which key sent the request: that key is busy (spinner, same size); the others wait shut.
  const [sent, setSent] = useState<"show" | "hide" | "list" | null>(null);
  const [err, setErr] = useState<Failure | null>(null);
  const unavailable = isUnavailable(header);
  // The owner's word, when there is one: `false` "not on my board", `true` "show anyway".
  const override = header.override_available ?? null;
  // A board that is only read is never handed back to BIOS, so the key says nothing of the kind.
  const readOnly = useSnap((s) => s.fans?.read_only === true);

  const send = async (key: "show" | "hide" | "list", available: boolean | null) => {
    if (sent !== null) return;
    setErr(null);
    setSent(key);
    try {
      await api.putFanHeaderAvailability(header.id, { available });
      await refreshFans();
    } catch (e) {
      setErr(caught(e));
    } finally {
      setSent(null);
    }
  };

  return (
    <span className="fan-hdr-availability" data-slot="fan-header-availability">
      {unavailable ? (
        <Button
          size="sm"
          variant="ghost"
          icon={<Eye size={14} />}
          busy={sent === "show"}
          disabled={readOnly || (sent !== null && sent !== "show")}
          onClick={() => void send("show", true)}
        >
          Show anyway
        </Button>
      ) : (
        <>
          <Button
            size="sm"
            variant="ghost"
            icon={<EyeSlash size={14} />}
            busy={sent === "hide"}
            disabled={readOnly || (sent !== null && sent !== "hide")}
            title={readOnly ? undefined : BACK_TO_BIOS}
            onClick={() => void send("hide", false)}
          >
            Not on my board
          </Button>
          {!readOnly && <span className="mute fan-back-note">{BACK_TO_BIOS}</span>}
        </>
      )}
      {override !== null && (
        <Button
          size="sm"
          variant="ghost"
          icon={<ListChecks size={14} />}
          busy={sent === "list"}
          disabled={sent !== null && sent !== "list"}
          onClick={() => void send("list", null)}
        >
          Use the board list
        </Button>
      )}
      {/* Compact under the keys (K2). No Details or Try again: the key that was refused stands
          right there, and pressing it again is the retry. */}
      {err && (
        <span className="fan-hdr-availability-note">
          <ErrorState compact error={err} next="Press the key again to retry." />
          <Button size="sm" variant="ghost" onClick={() => setErr(null)}>
            Dismiss
          </Button>
        </span>
      )}
    </span>
  );
}

/** One mode as a string that is equal for equal modes, whatever order the keys came in. */
function modeKey(m: FanMode): string {
  if (m.mode === "fixed") return `fixed:${m.percent}`;
  if (m.mode === "curve") return `curve:${sourceKey(m.source)}:${m.points.map((p) => `${p.temp_c}/${p.percent}`).join(",")}`;
  return "bios";
}

function HeaderEditor({ header, fans }: { header: FanHeaderStatus; fans: FansStatus }) {
  // A board canvas-rgb only reads is shown, never driven: every write control is disabled and the
  // daemon's reason stands once above the table.
  const readOnly = fans.read_only === true;
  const base = baseFloor(header.id, fans.floor_percent);
  // A short window flattens the curve (the same heights the short-window rules key on),
  // so the panel clears the window (#299).
  const short = usePageShort(810);
  const shorter = usePageShort(720);
  const curveAspect = shorter ? 0.4 : short ? 0.5 : 0.62;
  const [err, setErr] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  // The draft (#295): the editor's own mode, duty, points and source. What the user picked is what
  // the editor shows. A poll never writes to it; the service's mode comes in only through the
  // adoption below.
  const [chosen, setChosen] = useState<FanMode["mode"]>(header.mode.mode);
  const [percent, setPercent] = useState(header.mode.mode === "fixed" ? header.mode.percent : Math.max(base, 50));
  const [points, setPoints] = useState<CurvePoint[]>(header.mode.mode === "curve" ? header.mode.points : defaultCurve(base));
  const [source, setSource] = useState<TempSource>(header.mode.mode === "curve" ? header.mode.source : { type: "cpu" });
  // Undo and redo for the curve (#737, #473): the shared draft history, 100 steps, each step
  // named by the commit that made it. The history lives and dies with this editor (keyed on
  // header and profile), so an undo can never land in another fan or profile.
  const [curveHistory, setCurveHistory] = useState<History<CurvePoint[]>>(() =>
    historyOf((header.mode.mode === "curve" ? header.mode.points : defaultCurve(base)).map((p) => ({ ...p }))),
  );
  // The last point list actually committed. A drag updates the draft (`onChange`) step by step
  // without committing, so the previous list for a drag's commit is this, not the mid-drag draft.
  const committedPoints = useRef<CurvePoint[]>(
    (header.mode.mode === "curve" ? header.mode.points : defaultCurve(base)).map((p) => ({ ...p })),
  );
  const pointsTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The curve edit waiting for that timer, with the profile it was made in. Picking another header
  // closes this editor, so the edit is sent then instead of dropped with the timer (issue #295
  // review); a profile switch also closes it, and then the edit is dropped: the service would
  // write it into the profile just switched to, not the one it was made in.
  const pendingCurve = useRef<{ send: () => void; profile: string } | null>(null);
  // Writes sent and not yet answered, and whether a curve edit waits for its timer. While either
  // is true the draft is ahead of the service, so a poll that says otherwise is stale.
  const [writing, setWriting] = useState(0);
  const [unsent, setUnsent] = useState(false);
  // The service's mode (from the poll) the draft last agreed to, and the mode this editor last
  // sent. A polled mode that differs from the first, once nothing is pending, and from the second,
  // was set elsewhere (another client, a profile load): that is the one change the draft takes.
  const mode = header.mode;
  const serverKey = modeKey(mode);
  const [adopted, setAdopted] = useState<string | null>(serverKey);
  const [sentKey, setSentKey] = useState<string | null>(null);
  if (writing === 0 && !unsent) {
    // The poll has confirmed the mode this editor sent: clear the mark, so a later change by another
    // client back to that same mode is taken like any other (issue #295 review).
    if (sentKey !== null && serverKey === sentKey) setSentKey(null);
    if (adopted !== serverKey) {
      setAdopted(serverKey);
      if (serverKey !== sentKey) {
        // Set elsewhere: the draft is replaced, and any undo of this editor's own edits goes with it.
        setCurveHistory((h) => resetStep(h, (mode.mode === "curve" ? mode.points : points).map((p) => ({ ...p }))));
        setChosen(mode.mode);
        if (mode.mode === "fixed") setPercent(mode.percent);
        if (mode.mode === "curve") {
          setPoints(mode.points);
          setSource(mode.source);
        }
      }
    }
  }

  // The last committed list follows the service's curve when the service's curve changes (#737):
  // an adopted curve (or the confirmation of our own commit) is what an undo would replace, and
  // it is synced exactly once per adopted key, tracked in this one ref (#916 round 2). While a
  // write of ours is in flight or a curve edit waits for its timer, the draft is ahead of the
  // service, so a poll landing then is stale (#916): the sync waits for idle rather than taking
  // it, and a write merely settling never re-applies a key already synced — a failed refresh
  // after a good write must not rewind the baseline to the stale status (#916 review). A refused
  // write clears `applied` beside `setAdopted(null)` in `apply`, so when the draft snaps back
  // to the service's curve the baseline re-syncs with it, key unchanged or not.
  const baselineSync = useRef<{ key: string; applied: boolean }>({ key: serverKey, applied: true });
  useEffect(() => {
    if (adopted !== serverKey) return;
    const sync = baselineSync.current;
    if (sync.key === serverKey && sync.applied) return;
    if (writing > 0 || unsent) {
      baselineSync.current = { key: serverKey, applied: false };
      return;
    }
    baselineSync.current = { key: serverKey, applied: true };
    if (mode.mode === "curve") committedPoints.current = mode.points.map((p) => ({ ...p }));
  }, [adopted, serverKey, writing, unsent]); // eslint-disable-line react-hooks/exhaustive-deps -- adopted and serverKey name the mode

  useEffect(
    () => () => {
      // The editor is closing: a curve edit still waiting for its timer is sent now, not dropped.
      if (pointsTimer.current) {
        clearTimeout(pointsTimer.current);
        pointsTimer.current = null;
      }
      const flush = pendingCurve.current;
      pendingCurve.current = null;
      if (flush && getSnap().fans?.active_profile === flush.profile) flush.send();
    },
    [],
  );

  /** A curve edit that has not been sent yet is replaced by whatever the user chooses next. */
  const cancelCurve = useCallback(() => {
    if (pointsTimer.current) clearTimeout(pointsTimer.current);
    pointsTimer.current = null;
    pendingCurve.current = null;
    setUnsent(false);
  }, []);

  const apply = useCallback(async (next: FanMode) => {
    setErr(null);
    setBusy(true);
    setSentKey(modeKey(next));
    setWriting((n) => n + 1);
    try {
      await writeFanMode(header.id, next, (e) => {
        setErr(caught(e));
        // A refused write: the draft goes back to whatever the service says, and the baseline
        // sync re-applies to that curve when it snaps back (#916 round 2).
        setSentKey(null);
        setAdopted(null);
        baselineSync.current = { ...baselineSync.current, applied: false };
      });
      await refreshFans();
    } finally {
      setWriting((n) => n - 1);
      setBusy(false);
    }
  }, [header.id]);

  const setMode = (m: "bios" | "fixed" | "curve") => {
    cancelCurve();
    // A mode switch ends the curve edits an undo could name (#737).
    setCurveHistory((h) => resetStep(h, points.map((p) => ({ ...p }))));
    setChosen(m);
    if (m === "bios") void apply({ mode: "bios" });
    if (m === "fixed") {
      setPercent(clamp(percent, base, 100));
      void apply({ mode: "fixed", percent: clamp(percent, base, 100) });
    }
    if (m === "curve") {
      const pts = points.length >= MIN_POINTS ? points : defaultCurve(base);
      setCurveHistory((h) => resetStep(h, pts.map((p) => ({ ...p }))));
      committedPoints.current = pts.map((p) => ({ ...p }));
      setPoints(pts);
      void apply({ mode: "curve", source, points: pts });
    }
  };

  const commitPercent = (v: number) => {
    cancelCurve();
    const p = clamp(Math.round(v), base, 100);
    setPercent(p);
    void apply({ mode: "fixed", percent: p });
  };

  const commitCurve = useCallback((pts: CurvePoint[], undoLabel?: string, viaUndo = false) => {
    // Remember the list this commit replaces as one named step, unless the commit is the undo
    // or redo itself (#737, #473). The history's draft is the last committed list, so the step
    // pushed is exactly the baseline `committedPoints` names.
    if (!viaUndo) {
      const prev = committedPoints.current.map((p) => ({ ...p }));
      if (JSON.stringify(prev) !== JSON.stringify(pts)) {
        setCurveHistory((h) => recordStep(h, pts.map((p) => ({ ...p })), { label: undoLabel ?? "Undo the last curve change" }));
      }
    }
    committedPoints.current = pts.map((p) => ({ ...p }));
    setPoints(pts);
    cancelCurve();
    setUnsent(true);
    const send = () => apply({ mode: "curve", source, points: pts });
    pendingCurve.current = { send, profile: fans.active_profile };
    pointsTimer.current = setTimeout(() => {
      pointsTimer.current = null;
      pendingCurve.current = null;
      setUnsent(false);
      void send();
    }, 250);
  }, [apply, cancelCurve, fans.active_profile, source]);

  /** A chart commit (a drag or an arrow key), named for the point it moved (#737). */
  const commitCurveFromChart = (pts: CurvePoint[]) => {
    const prev = [...committedPoints.current].sort((a, b) => a.temp_c - b.temp_c);
    const changed = pts.findIndex((p, j) => !prev[j] || p.temp_c !== prev[j].temp_c || p.percent !== prev[j].percent);
    commitCurve(pts, changed >= 0 ? `Undo the move of point ${changed + 1}` : "Undo the last curve change");
  };

  /** The temperatures point `i` may take without passing a neighbour (A-149): the chart's
   * bounds, applied to the typed field too, so a typed value stops next to the neighbouring
   * point. A point on the same temperature is neither neighbour, so a duplicate already on
   * screen can be typed away; when the strict neighbours squeeze the range empty, the point
   * collapses to its own temperature and the field stays usable. */
  const tempBoundsFor = (i: number): { lo: number; hi: number } => {
    const me = points[i];
    let lo = 20;
    let hi = 100;
    points.forEach((p, j) => {
      if (j === i || !me) return;
      if (p.temp_c < me.temp_c) lo = Math.max(lo, p.temp_c + 1);
      else if (p.temp_c > me.temp_c) hi = Math.min(hi, p.temp_c - 1);
    });
    if (lo > hi && me) {
      return { lo: me.temp_c, hi: me.temp_c };
    }
    return { lo, hi };
  };

  /** A temperature no point sits on, for Add point (A-149): ten past the last point when there
   * is room, else the middle of a gap between points, else ten before the first. Null when no
   * integer temperature is free. */
  const freeTemp: number | null = (() => {
    const temps = points.map((p) => p.temp_c).sort((a, b) => a - b);
    const last = temps[temps.length - 1];
    if (last === undefined) return 50;
    if (last < 100) {
      const t = Math.min(100, Math.round(last + 10));
      if (t > last) return t;
    }
    for (let j = 0; j + 1 < temps.length; j++) {
      const a = temps[j]!;
      const b = temps[j + 1]!;
      if (b - a >= 2) {
        const t = a + Math.floor((b - a) / 2);
        if (t > a && t < b) return t;
      }
    }
    const first = temps[0]!;
    if (first > 20) {
      const t = Math.max(20, Math.round(first - 10));
      if (t < first) return t;
    }
    return null;
  })();

  /** Puts the previous point list back through the same commit path (#737). */
  const undoCurve = useCallback(() => {
    const next = undoStep(curveHistory);
    if (next === curveHistory) return;
    setCurveHistory(next);
    commitCurve(next.draft, undefined, true);
  }, [curveHistory, commitCurve]);

  /** Puts the undone point list back through the same commit path (#473). */
  const redoCurve = useCallback(() => {
    const next = redoStep(curveHistory);
    if (next === curveHistory) return;
    setCurveHistory(next);
    commitCurve(next.draft, undefined, true);
  }, [curveHistory, commitCurve]);

  const undoLabel = curveHistory.pastLabels[curveHistory.pastLabels.length - 1] || "Undo the last curve change";
  const redoRawLabel = curveHistory.futureLabels[0] ?? "";
  const redoLabel = redoRawLabel ? redoRawLabel.replace(/^Undo\b/, "Redo") : "Redo";

  // Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y are the curve's undo and redo (#473), through the shared
  // guard: a key in a text field, a select or an open surface, or with AltGr, stays that
  // surface's own, and with no step to take the key is left alone entirely.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!canTakeEditorKey(event, chosen !== "curve")) return;
      const key = event.key.toLowerCase();
      if (key === "z") {
        if (event.shiftKey) {
          if (!canRedo(curveHistory)) return;
          event.preventDefault();
          redoCurve();
        } else {
          if (!canUndo(curveHistory)) return;
          event.preventDefault();
          undoCurve();
        }
        return;
      }
      if (key === "y") {
        if (!canRedo(curveHistory)) return;
        event.preventDefault();
        redoCurve();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [chosen, curveHistory, undoCurve, redoCurve]);

  const sourceOptions = fans.temps.map((t) => ({ value: sourceKey(t.source), label: t.label }));
  const currentTemp = tempFor({ mode: "curve", source, points }, fans.temps);
  const currentDuty = dutyFor(points, currentTemp);

  // Issue #130: the hot line for this curve's source kind. A Fixed header has no curve
  // source: the service watches it against the CPU, or against the graphics card when the card's
  // fans are the only ones, with no motherboard chip (#925).
  const [hotErr, setHotErr] = useState<Failure | null>(null);
  // Which control sent the hot limit: the figure (`set`) or Reset (`reset`). That one is busy;
  // the other waits shut.
  const [hotSent, setHotSent] = useState<"set" | "reset" | null>(null);
  const fixedSource: "cpu" | "gpu" = graphicsFansOnly(fans) ? "gpu" : "cpu";
  const hotKind: HotKind = chosen === "curve" ? source.type : fixedSource;
  const hotRow = (fans.hot ?? []).find((h) => h.kind === hotKind) ?? null;
  // The short name the daemon's own reason uses for this source, so the floor sentence and the
  // status say the same thing: "CPU", "GPU", or a board sensor's own name.
  const hotSource: TempSource = chosen === "curve" ? source : { type: fixedSource };
  const hotSourceName = hotSource.type === "board" ? hotSource.name : hotSource.type.toUpperCase();

  /** Sends the whole set of hot limits with one kind changed (`null` = automatic).
   * Resolves true when the service accepted it, false when the PUT failed (422). */
  const commitHot = async (value: number | null): Promise<boolean> => {
    setHotSent(value === null ? "reset" : "set");
    setHotErr(null);
    const limits: HotLimits = { cpu_c: null, gpu_c: null, board_c: null };
    for (const row of fans.hot ?? []) {
      const v = row.user_set ? row.limit_c : null;
      if (row.kind === "cpu") limits.cpu_c = v;
      if (row.kind === "gpu") limits.gpu_c = v;
      if (row.kind === "board") limits.board_c = v;
    }
    if (hotKind === "cpu") limits.cpu_c = value;
    if (hotKind === "gpu") limits.gpu_c = value;
    if (hotKind === "board") limits.board_c = value;
    try {
      await api.putFanHot(limits, fans.hot_limits_rev);
      await refreshFans();
      return true;
    } catch (e) {
      // Another window saved the hot limits first (#473): say so, and read the saved limits
      // back so the rows on screen are the ones in force.
      const stale = staleWriteOf<HotLimits>(e);
      if (stale) {
        setHotErr(new Error(CONFLICT_MESSAGE));
        await refreshFans().catch(() => undefined);
        return false;
      }
      setHotErr(caught(e));
      return false;
    } finally {
      setHotSent(null);
    }
  };

  // A header with no duty reading (tach only, or not read, #279) cannot be set from here.
  const cannotSet = !isUnavailable(header) && !canDrive(header);
  const manual = chosen !== "bios";
  const current = chosen;
  // The chip is doing something else than what was asked for: the daemon handed it back.
  const handedBack = !readOnly && header.on_bios && mode.mode !== "bios";
  // What the daemon says about this header, in words that name it. The words are on the page for
  // the eye; the reader of a screen hears one stable sentence per KIND of reason. Every reason
  // the service sends is stable (it names the limit or the fixed ceiling, never a live reading),
  // so no change in temperature can be read out again.
  const reasonText = header.override_reason && !readOnly
    ? handedBack
      ? `canvas-rgb handed ${header.label} back to BIOS: ${header.override_reason}`
      : `canvas-rgb overrode ${header.label}: ${header.override_reason}`
    : null;
  // The status stays in the page whether it has anything to say or not: the reason, an error and
  // "Applying" fill room that is already reserved, so a commit or a hot floor never grows the
  // panel, never flashes its scrollbar and never moves the points (#109). It stands under the
  // control it explains: the chart, the duty or the mode note.
  // A fan stopped under a mode that asks it to run is said by its measured duty, never as
  // all-normal (#741): the asks-for figure is the draft's, the at figure is the header's.
  const stoppedAsk =
    isStopped(header) && chosen !== "bios"
      ? chosen === "fixed"
        ? `Fixed asks for ${Math.round(percent)}%; this header is at ${header.pwm_percent ?? 0}%.`
        : currentDuty === null
          ? `The curve has no temperature reading; this header is at ${header.pwm_percent ?? 0}%.`
          : `The curve asks for ${Math.round(currentDuty)}%; this header is at ${header.pwm_percent ?? 0}%.`
      : null;
  const quiet = readOnly
    ? "Read only."
    : stoppedAsk ??
      {
        bios: "The BIOS is in charge of this fan.",
        fixed: "Fixed duty is in charge; nothing is overriding it.",
        curve: "The curve is in charge; nothing is overriding it.",
      }[chosen];
  const status = (
    <div className="fan-status" data-slot="fan-status">
      {/* The refusal covers the whole reserved status row, so the reason and quiet words are
          absent while it stands; the empty box keeps the row's height and its focus target. */}
      {err ? (
        <div className="fan-status-reason" data-slot="fan-status-reason" aria-hidden="true" />
      ) : (
        <StatusReason text={reasonText} warn={handedBack} quiet={quiet} />
      )}
      <div className="fan-status-line" data-slot="fan-status-line">
        {/* Compact in the reserved row (K2, #109). No Details or Try again: the control that was
            refused stands above, and changing it again is the retry. */}
        <ErrorState compact tooltip className="fan-status-error" error={err} next="Make the change again to retry." />
        <span className="fan-status-busy mute" role="status" aria-busy={busy || undefined}>
          <WaitMark busy={busy} label="Applying" />
        </span>
      </div>
    </div>
  );

  // The compact "don't exceed" control, shared by Fixed (the CPU or GPU kind, as the
  // service treats it) and Curve. It sits in the floor note, under the sentence it
  // sets, never in a Field of its own, so it adds the least height to the panel.
  // The words, the figure and its state stay together on one line (they wrap as one group);
  // Reset shows only once the user has set a limit, as a settings reset usually does.
  const hotControls = hotRow && (
    <span className="hot-controls">
      <span className="hot-main">
        <span className="mute">Don&apos;t exceed</span>
        <NumberField
          label="Don't exceed temperature"
          min={40}
          max={hotRow.max_settable_c}
          value={hotRow.limit_c}
          unit="°C"
          busy={hotSent === "set"}
          disabled={readOnly || hotSent === "reset"}
          onCommit={(v) => void commitHot(v)}
        />
      </span>
      <span className="hot-tail">
        {/* Not drawn: the same key, so it holds exactly the room of Reset. "automatic" and the key
            are then the same width and the row wraps the same way in both states. */}
        <Button
          size="sm"
          variant="ghost"
          icon={<ArrowClockwise size={14} />}
          busy={false}
          disabled
          tabIndex={-1}
          aria-hidden="true"
          className="hot-sizer"
        >
          Reset to default
        </Button>
        {hotRow.user_set ? (
          <Button
            size="sm"
            variant="ghost"
            icon={<ArrowClockwise size={14} />}
            busy={hotSent === "reset"}
            disabled={readOnly || hotSent === "set"}
            onClick={() => void commitHot(null)}
          >
            Reset to default
          </Button>
        ) : (
          <span className="mute">default</span>
        )}
      </span>
    </span>
  );
  // Compact under the limit (K2). No Details or Try again: the field that was refused stands
  // above it, and setting it again is the retry.
  const hotError = hotErr && (
    <ErrorState compact error={hotErr} next="Set the limit again to retry." />
  );
  // Issue #297: a CPU line at or under the fixed warning threshold (60 °C) keeps the closed-loop
  // hold engaged almost all the time, so the fans run hard to hold it. The sentence states the
  // fixed rule and nothing it cannot know: it never claims to know where this CPU idles. It is one
  // line: the sentence is short enough to fit the right panel at 390 as well as at 1440, and the
  // note's own sentence is cut to its short form while it shows, so the panel adds one line and
  // not three (#109, #294, #299).
  const hotIdle = hotRow?.user_set === true && cpuLimitInIdleRange(hotKind, hotRow.limit_c);
  const hotIdleWarning = hotIdle && hotRow && (
    <span className="hot-warn" role="status" data-slot="hot-idle-warning">
      <WarningCircle size={14} aria-hidden="true" />
      <span>Below {CPU_IDLE_LIMIT_C} °C the fans run hard to hold this line.</span>
    </span>
  );

  return (
    <Panel
      ref={scrollFocus}
      title={header.label}
      className={isUnavailable(header) ? "fan-unavailable" : undefined}
      actions={
        <span className="fan-hdr-actions">
          {/* Issue #146: the key that takes a header off this board. A header the board does not
              route says its own thing in the panel's body instead, so it is not here twice. */}
          {!isUnavailable(header) && <HeaderAvailability header={header} />}
          <span className="rpm-readout">
            {header.rpm === null ? <UnreadValue label="RPM" words="speed not read" /> : <AnimatedNumber value={header.rpm} />}
            {/* "speed not read" already says what is missing: no unit beside the words. */}
            {header.rpm !== null && <span className="unit">RPM</span>}
          </span>
        </span>
      }
    >
      {isUnavailable(header) ? (
        <div className="stack" style={{ gap: "var(--s15)" }}>
          <p className="mute">
            {header.override_available === false
              ? "You marked this header as not on your board, so there is no mode to set."
              : "Not on this board: this header is not fitted on your board, so there is no mode to set."}
          </p>
          <HeaderAvailability header={header} />
        </div>
      ) : (
      <div className="stack" style={{ gap: "var(--s15)" }}>
        <Segmented<"bios" | "fixed" | "curve">
          label={`${header.label} mode`}
          value={current}
          disabled={readOnly}
          options={[
            // BIOS stays open: it is how a header with no duty reading goes back to the chip.
            { value: "bios", label: "BIOS" },
            { value: "fixed", label: "Fixed %", disabled: cannotSet },
            { value: "curve", label: "Curve", disabled: cannotSet },
          ]}
          onChange={setMode}
        />

        {cannotSet ? (
          // The daemon writes a duty and then reads it back (`fans.rs` `write_and_verify`); with no
          // duty reading the write cannot be confirmed and the header goes back to BIOS. So the
          // editor offers no Fixed or Curve here, the same as the bulk bar; BIOS is still offered.
          <p className="mute" data-slot="fan-cannot-set">
            {noDutyWhy(header)}
          </p>
        ) : (
        <>
        {chosen === "bios" && (
          <p className="mute">Chip auto control. Lowest speed off.</p>
        )}
        {chosen === "bios" && status}

        {manual && (
          <div className="rule fan-floor-note">
            <span>
              Lowest speed <span className="fig" style={{ color: "var(--ink)" }}><AnimatedNumber value={base} />%</span>. {hotIdle ? hotRuleShortText(hotRow?.limit_c, hotRow?.ceiling_c) : hotRuleText(hotRow?.limit_c, hotSourceName, hotRow?.ceiling_c)}
            </span>
            {hotControls}
            {hotIdleWarning}
            {hotError}
          </div>
        )}

        {chosen === "fixed" && (
          <Field label={`Set to ${Math.round(percent)}%`}>
            <div className="row-wrap field-slider">
              <Slider
                label={`${header.label} duty`}
                min={base}
                max={100}
                value={percent}
                floor={base}
                busy={busy}
                disabled={readOnly}
                onChange={setPercent}
                onCommit={commitPercent}
              />
              <NumberField
                label={`${header.label} duty value`}
                min={base}
                max={100}
                value={percent}
                unit="%"
                disabled={readOnly}
                onCommit={commitPercent}
              />
            </div>
          </Field>
        )}
        {chosen === "fixed" && status}

        {chosen === "curve" && (
          <>
            <Field label="Temperature source">
              <div className="row-wrap">
                <Select
                  label={`${header.label} temperature source`}
                  value={sourceKey(source)}
                  options={sourceOptions}
                  disabled={readOnly}
                  onChange={(k) => {
                    const s = sourceFromKey(k);
                    cancelCurve();
                    setCurveHistory((h) => resetStep(h, points.map((p) => ({ ...p }))));
                    setSource(s);
                    void apply({ mode: "curve", source: s, points });
                  }}
                />
              </div>
            </Field>
            <FanCurveEditor
              header={header.id}
              points={points}
              floor={base}
              currentTemp={currentTemp}
              currentDuty={currentDuty}
              hot={hotRow}
              onChange={setPoints}
              onCommit={commitCurveFromChart}
              onHotCommit={(v) => commitHot(v)}
              aspect={curveAspect}
              disabled={readOnly}
            />
            {status}
            <div className="curve-rows">
              {points.map((p, i) => (
                <div className="curve-row" key={i}>
                  <span className="curve-row-index">{i + 1}</span>
                  <NumberField
                    label={`Point ${i + 1} temperature`}
                    min={20}
                    max={100}
                    value={p.temp_c}
                    unit="°C"
                    disabled={readOnly}
                    onCommit={(v) => {
                      const { lo, hi } = tempBoundsFor(i);
                      const clamped = Math.min(hi, Math.max(lo, v));
                      const next = points.map((q, j) => (j === i ? { ...q, temp_c: clamped } : q));
                      commitCurve([...next].sort((a, b) => a.temp_c - b.temp_c), `Undo the move of point ${i + 1}`);
                    }}
                  />
                  <NumberField
                    label={`Point ${i + 1} percent`}
                    min={base}
                    max={100}
                    value={p.percent}
                    unit="%"
                    disabled={readOnly}
                    onCommit={(v) => {
                      const next = points.map((q, j) => (j === i ? { ...q, percent: v } : q));
                      commitCurve(next, `Undo the move of point ${i + 1}`);
                    }}
                  />
                  <IconButton
                    label={`Remove point ${i + 1}`}
                    size="sm"
                    disabled={readOnly || points.length <= MIN_POINTS}
                    icon={<X size={14} />}
                    onClick={() => commitCurve(points.filter((_, j) => j !== i), `Undo remove point ${i + 1}`)}
                  />
                </div>
              ))}
              <div className="row-wrap">
                <Button
                  size="sm"
                  icon={<Plus size={14} />}
                  disabled={readOnly || points.length >= MAX_POINTS || freeTemp === null}
                  title={
                    freeTemp === null && points.length < MAX_POINTS
                      ? "No free temperature between the points. Move a point to make room."
                      : undefined
                  }
                  onClick={() => {
                    if (freeTemp === null) return;
                    commitCurve([...points, { temp_c: freeTemp, percent: Math.max(base, 100) }].sort((a, b) => a.temp_c - b.temp_c), "Undo add point");
                  }}
                >
                  Add point
                </Button>
                {canUndo(curveHistory) && (
                  <Button size="sm" variant="ghost" icon={<ArrowCounterClockwise size={14} />} disabled={readOnly} onClick={undoCurve}>
                    {undoLabel}
                  </Button>
                )}
                {canRedo(curveHistory) && (
                  <Button size="sm" variant="ghost" icon={<ArrowClockwise size={14} />} disabled={readOnly} onClick={redoCurve}>
                    {redoLabel}
                  </Button>
                )}
                <span className="mute fig" style={{ fontSize: "var(--t14)" }}>
                  <AnimatedNumber value={points.length} /> of {MAX_POINTS} points
                </span>
              </div>
            </div>
          </>
        )}

        {chosen === "fixed" && (
          <p className="mute" style={{ fontSize: "var(--t14)" }}>
            Running at{" "}
            <Figure unit="%">
              {header.pwm_percent === null ? <UnreadValue label="Duty" /> : <AnimatedNumber value={header.pwm_percent} />}
            </Figure>
          </p>
        )}
        </>
        )}
      </div>
      )}
    </Panel>
  );
}
