"use client";

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { usePathname } from "next/navigation";
import { CheckCircle, CircleDashed, MagnifyingGlass, Pause, Play, Warning, WarningOctagon, X } from "@phosphor-icons/react";
import { Button, IconButton, Swap } from "@/components/Button";
import { IconSwap } from "@/components/IconSwap";
import { Crossfade } from "@/components/Crossfade";
import { BrandMark, Wordmark } from "@/components/BrandMark";
import { Popover } from "@/components/Popover";
import { ErrorState } from "@/components/ErrorState";
import { api } from "@/lib/endpoints";
import { deviceRows } from "@/lib/deviceRows";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { caught, type Failure } from "@/lib/errors";
import { links, playing, problems, type SceneFaults, type Tone } from "@/lib/status";
import { patchSnap, refreshAfterOutput, refreshStatus, useSnap } from "@/lib/store";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { RunningPresetName, useTrackRunningPreset } from "@/shell/RunningPresetName";
import { StripSlot } from "@/shell/PageHeader";
import { fitBar } from "@/shell/barFit";
import { pageHasBarActions } from "@/shell/pagePaths";
import styles from "@/shell/StatusStrip.module.css";

/** What the strip says when nothing is wrong: the links are the whole claim (#741). */
const ALL_GOOD = "All links connected";

/** The icon of the mark: a tick when all is well, a warning when it is not. */
function markIcon(tone: Tone) {
  if (tone === "down") return <WarningOctagon size={14} weight="fill" />;
  if (tone === "warn") return <Warning size={14} weight="fill" />;
  if (tone === "work") return <CircleDashed size={14} />;
  return <CheckCircle size={14} weight="fill" />;
}

/**
 * The strip: what the lights are doing.
 *
 * One row, in plain words: what is playing (with a chip of the running light's own colour),
 * how it is going, and the control. When everything is well the state collapses into one
 * quiet "all connected" mark; when something is not, the mark says what it is, in the colour
 * of that kind of fault, and it stays there until the fault clears. A link that is still
 * coming up is named, so the reader knows which one it is.
 *
 * The precise numbers - the measured frame rate, each link's state - are one click away, in
 * the panel that hangs under the mark.
 *
 * The row is the same height and the same width in every state: the mark's text grows into
 * the space beside it and the controls stay where they are, so the page below the strip never
 * moves when the daemon answers or something breaks.
 */
export function StatusStrip({
  onOpenPalette,
  detailsOpen,
  onDetailsOpen,
}: {
  onOpenPalette?: () => void;
  /** Whether the details panel is open. The command palette opens it too, so the state lives
   *  in the shell. */
  detailsOpen: boolean;
  onDetailsOpen: (open: boolean) => void;
}) {
  const status = useSnap((s) => s.status);
  const statusError = useSnap((s) => s.statusError);
  const statusFault = useSnap((s) => s.statusFault);
  const effects = useSnap((s) => s.effects);
  const devices = useSnap((s) => s.devices);
  const lights = useSnap((s) => s.lights);
  const chains = useSnap((s) => s.chains);
  const scenesAnswer = useSnap((s) => s.scenes);
  const scenesError = useSnap((s) => s.scenesError);
  const [busy, setBusy] = useState(false);
  const stripRef = useRef<HTMLDivElement>(null);
  const rowRef = useRef<HTMLDivElement>(null);
  const markRef = useRef<HTMLButtonElement>(null);
  // R8: the row count is seeded at render, from whether this page draws keys of its own, so a
  // phone's bar is its final height before the first measurement runs and nothing below it jumps
  // between navigation and the effect. `fitBar` publishes the measured count beside it.
  const pathname = usePathname();
  const seedRows = pageHasBarActions(pathname) ? "2" : "1";
  const [measured, setMeasured] = useState<{ path: string; rows: "1" | "2" } | null>(null);
  const rows = measured && measured.path === pathname ? measured.rows : seedRows;

  // One rule, measured from the strip's own content box (#586 fix pass 1 B9, B10, B12, B13):
  //  - the context and the secondary keys stay in the bar while they fit; otherwise the page draws
  //    the context at the head of its body and the keys in the overflow (CSS shows one copy);
  //  - a page with keys of its own holds two rows on a phone in every state (R7); a page without
  //    them never takes a second row;
  //  - now playing lives in the strip only while the rail's deck is collapsed, never twice; a name
  //    the row cannot hold is said at the head of the page body instead.
  // All of it is decided from the strip's box, never from a viewport guess.
  useEffect(() => {
    const strip = stripRef.current;
    const row = rowRef.current;
    if (!strip || !row) return;
    const publishHeight = () => {
      document.documentElement.style.removeProperty("--strip-h");
      document.documentElement.style.setProperty("--strip-h", `${strip.offsetHeight}px`);
    };
    const update = () => {
      const root = document.documentElement;
      const deck = document.querySelector<HTMLElement>(".rail-deck");
      root.dataset.nowWhere = deck && getComputedStyle(deck).display !== "none" ? "rail" : "strip";
      // `data-measure` stops everything shrinking, so what is measured is what each part needs.
      strip.dataset.measure = "";
      const fit = fitBar(strip, row, pageHasBarActions(pathname));
      delete strip.dataset.measure;
      root.dataset.barContext = fit.context;
      root.dataset.barSecondary = fit.secondary;
      // Same answer, same object: a new one on every measurement would re-render the strip forever.
      setMeasured((prev) => (prev && prev.path === pathname && prev.rows === fit.rows ? prev : { path: pathname, rows: fit.rows }));
      strip.dataset.barNow = fit.now;
      // B11: one place says the name. The page's copies read this and leave it out.
      if (root.dataset.nowWhere === "strip" && fit.now === "gone") root.dataset.nowWhere = "body";
      // B8: the status words and the now-playing detail step down by the strip's own container
      // rules. Whenever one of them is not drawn, the page body gets its home.
      const gone = (selector: string) => {
        const el = row.querySelector(selector);
        return el !== null && getComputedStyle(el).display === "none";
      };
      const detailGone = root.dataset.nowWhere === "strip" && gone(".strip-now-detail");
      const nameGone = root.dataset.nowWhere === "body";
      root.dataset.barStatus = gone(".strip-mark-text") || detailGone || nameGone ? "body" : "bar";
      publishHeight();
      row.dispatchEvent(new Event("barfit"));
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(row);
    ro.observe(strip);
    const mo = new MutationObserver(update);
    mo.observe(strip, { childList: true, subtree: true, characterData: true });
    // The faces arrive after the first measurement and change every width.
    let gone = false;
    void document.fonts?.ready.then(() => {
      if (!gone) update();
    });
    return () => {
      gone = true;
      ro.disconnect();
      mo.disconnect();
      // A window with no strip (the onboarding) has nothing that moved out of it.
      for (const key of ["barContext", "barSecondary", "barStatus", "nowWhere"]) delete document.documentElement.dataset[key];
      document.documentElement.style.removeProperty("--strip-h");
    };
  }, [pathname]);

  const known = status !== null;
  const offline = known === false && statusError !== null;
  const paused = status ? status.power === "paused" : false;

  // What is playing.
  const now = playing(status, effects);
  // The strip names the scene, so no one effect's preset belongs after it.
  const presetId: string | null = null;
  useTrackRunningPreset(presetId);
  // A group that cannot light and a scene list that could not be read are said in the mark, at
  // every width, so the row never claims "All connected" over a dark group.
  const faults = useMemo<SceneFaults>(
    () => ({
      dark: (scenesAnswer?.group_states ?? []).filter((g) => g.failed !== null).length,
      unread: scenesAnswer === null && scenesError !== null,
    }),
    [scenesAnswer, scenesError],
  );
  const list = problems(status, statusFault, faults);
  // #580 R2, R14, C1, C2 with #920 A-057: the mark counts every note when a note is live, and
  // says so when the counted notes are all hidden. A dismissed note never supplies the mark's
  // words or colour while something else is wrong: the first entry that is not dismissed does,
  // and a red (down) entry behind a dismissed one is named in words as well as colour. A new
  // fault that is not dismissed keeps the count presentation it has today, same kind or not.
  // The popover still shows the whole list whenever the mark shows a count.
  const faultEntries = list.filter((p) => p.fault);
  const warnings = faultEntries.length;
  const liveEntries = list.filter((p) => !p.dismissed);
  const firstLive = liveEntries[0];
  const hasLiveFault = faultEntries.some((p) => !p.dismissed);
  const allDismissed = warnings > 0 && faultEntries.every((p) => p.dismissed) && liveEntries.length === 0;
  const countText = `${warnings} warning${warnings === 1 ? "" : "s"}${allDismissed ? ", dismissed" : ""}`;
  // The headline: a red live entry that a dismissed entry at the head would hide, else the
  // count while a fault is live, else the first live entry's own words, else the dismissed
  // count, else the first entry (still coming up) or all-clear.
  const headlineRed = firstLive && firstLive.tone === "down" && list[0]?.dismissed ? firstLive : undefined;
  const markText = headlineRed
    ? headlineRed.text
    : hasLiveFault
      ? countText
      : (firstLive?.text ?? (warnings > 0 ? countText : (list[0]?.text ?? ALL_GOOD)));
  // The colour follows the same entry as the words: the first live one, or the dismissed note
  // when it is the only thing wrong.
  const tone: Tone = firstLive?.tone ?? list[0]?.tone ?? "ok";
  const showCount = !headlineRed && (hasLiveFault || (warnings > 0 && liveEntries.length === 0));
  // The words are always the full sentence; the container rules drop them when the strip is too
  // narrow, and the button's own label still carries them (#586 R4).
  // The accessible name is always the full sentence, including ", dismissed" (fix pass 2): the
  // phone's visible number is short, but the button must still say what the count means.
  const fullText = markText;
  // The swatch's own name, for the widths where the effect's name is dropped from the row.
  // Before the daemon has answered there is nothing to name: the row says why, never a bare dash.
  // The daemon that is up with its engine not answering (#241) is not offline: its engine is.
  const nowName = status
    ? now.name
    : statusFault === "engine"
      ? "Engine not answering"
      : offline
        ? "Offline"
        : "Connecting";
  const swatchLabel = nowName === "—" ? "Nothing is running" : nowName;
  // Each link and what it is doing: the panel shows them all, one after another.
  const linkList = links(status, statusFault);
  // With a count the mark is a summary, so the panel has to carry every problem including the
  // first; without one the mark already says the first problem and the panel adds the rest.
  const shownProblems = warnings > 0 ? list : list.slice(1);
  // #741: the away entry is the mark's own words, and the popover names the devices behind
  // the count when the device list has arrived.
  // The names are the Devices rows' own, so a renamed light reads the same in both places.
  const awayNames = deviceRows({ devices: devices ?? [], lights, chains })
    .filter((g) => !g.device.connected)
    .map((g) => g.rows[0]!.name);
  const popoverProblems = [...shownProblems, ...(list[0]?.devices ? [list[0]] : [])].filter(
    (p, i, all) => all.indexOf(p) === i,
  );

  const [againError, setAgainError] = useState<{ action: "dismiss" | "show"; error: Failure } | null>(null);
  const [busyKeys, setBusyKeys] = useState<ReadonlySet<string>>(() => new Set());
  const pendingFocus = useRef<{ key: string; want: "Dismiss" | "Show again" } | null>(null);
  // The failed press, with the power and page it failed on: a change of either clears it. `resume`
  // is the key that was pressed, which the line names whatever the power did meanwhile.
  const [powerError, setPowerError] = useState<{ error: Failure; resume: boolean; paused: boolean; at: string } | null>(null);
  const powerKey = useRef<HTMLButtonElement>(null);
  const here = useRef({ paused, at: pathname });
  useEffect(() => {
    here.current = { paused, at: pathname };
  });
  if (powerError && (powerError.paused !== paused || powerError.at !== pathname)) setPowerError(null);
  // The popover shut: its line goes with it.
  if (againError && !detailsOpen) setAgainError(null);
  const againPlace = useInlinePlace();
  const open = useRef(detailsOpen);
  useEffect(() => {
    open.current = detailsOpen;
    if (!detailsOpen) pendingFocus.current = null;
  }, [detailsOpen]);
  // After Dismiss or Show again replaces the button in the same row, hand focus to the new button
  // so keyboard users never fall back to the page body.
  useEffect(() => {
    const pending = pendingFocus.current;
    if (!pending || !detailsOpen) return;
    const entry = popoverProblems.find((p) => p.key === pending.key);
    if (!entry) {
      pendingFocus.current = null;
      return;
    }
    const nowHas = entry.dismissed ? "Show again" : entry.kind === "saved_file_set_aside" ? "Dismiss" : null;
    if (!nowHas) {
      pendingFocus.current = null;
      return;
    }
    if (nowHas !== pending.want) return;
    const row = document.querySelector<HTMLElement>(
      `.strip-details-problems [data-fault-key="${CSS.escape(pending.key)}"]`,
    );
    const target = row?.querySelector<HTMLButtonElement>("button");
    if (target?.isConnected && target.textContent?.trim() === pending.want) {
      target.focus();
      pendingFocus.current = null;
    }
  }, [detailsOpen, popoverProblems]);
  const setKeyBusy = (key: string, busy: boolean) => {
    setBusyKeys((prev) => {
      const next = new Set(prev);
      if (busy) next.add(key);
      else next.delete(key);
      return next;
    });
  };
  const dismissNote = async (key: string) => {
    setAgainError(null);
    setKeyBusy(key, true);
    pendingFocus.current = { key, want: "Show again" };
    try {
      await api.dismissFault(key);
      await refreshStatus();
    } catch (e) {
      pendingFocus.current = null;
      againPlace("The note was not dismissed:", e, () => setAgainError({ action: "dismiss", error: caught(e) }), () => open.current);
    } finally {
      setKeyBusy(key, false);
    }
  };
  const showAgain = async (key: string) => {
    setAgainError(null);
    setKeyBusy(key, true);
    pendingFocus.current = { key, want: "Dismiss" };
    try {
      await api.showFaultAgain(key);
      await refreshStatus();
    } catch (e) {
      pendingFocus.current = null;
      againPlace("The note was not shown again:", e, () => setAgainError({ action: "show", error: caught(e) }), () => open.current);
    } finally {
      setKeyBusy(key, false);
    }
  };

  const togglePower = async () => {
    if (!status) return;
    setBusy(true);
    setPowerError(null);
    try {
      await api.patchOutput({ power: paused ? "running" : "paused", brightness: null, warmth: null });
      patchSnap({ status: { ...status, power: paused ? "running" : "paused" } });
      // The pause is saved in the settings too: this window must hold their new `rev` (#473).
      await refreshAfterOutput();
    } catch (e) {
      setPowerError({ error: caught(e), resume: paused, ...here.current });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="strip" role="status" aria-label="Status" ref={stripRef} data-bar-rows={rows}>
      <div className="strip-inner">
        <div className="strip-row" ref={rowRef}>
        <span className="strip-brand">
          <BrandMark size={16} />
          <Wordmark />
        </span>

        {/* The page's own title and context, filled in by the page (R2). Until it does — a page
            that threw before writing one — the strip says the route's own name (#936 A-263). */}
        <StripSlot kind="title" />

        {/* What the lights are doing, with a chip of the running light's own colour. */}
        <span className="strip-now">
          {/* The swatch is the only part of "now playing" left below 1280, where the effect's
              name is dropped from the row: its label carries the name to a screen reader. */}
          <span
            className="strip-swatch"
            data-paused={paused ? "true" : "false"}
            data-idle={known ? "false" : "true"}
            role="img"
            aria-label={swatchLabel}
            data-tip={swatchLabel}
          />
          <span className="strip-now-text">
            <span className="strip-effect-name">
              {nowName}
              <RunningPresetName effectId={presetId} />
            </span>
            {now.detail && (
              <span className="strip-now-detail" data-count={now.count ? "true" : "false"}>
                {now.detail}
              </span>
            )}
          </span>
        </span>

        {/* How it is going: one quiet mark when all is well, words when it is not. */}
        <button
          ref={markRef}
          type="button"
          className="strip-mark"
          data-tone={tone}
          data-dismissed={allDismissed ? "true" : undefined}
          aria-label={fullText}
          data-tip={fullText}
          aria-expanded={detailsOpen}
          onClick={() => onDetailsOpen(!detailsOpen)}
        >
          <Crossfade swapKey={`${tone}:${fullText}`}>
            <span className="strip-mark-icon" data-count={showCount ? String(warnings) : undefined} aria-hidden="true">
              {markIcon(tone)}
            </span>
            <span className="strip-mark-text" data-muted={allDismissed ? "true" : undefined}>{markText}</span>
          </Crossfade>
        </button>

        {/* The page's keys own their slot: on a phone only a primary action that cannot fit in
            the first row moves to the second. Pause and search stay in the same place on every
            page (B12). */}
        <span className="strip-page-actions">
          <StripSlot kind="actions" />
        </span>

        <span className="strip-controls">
          {known ? (
            <Button
              ref={powerKey}
              size="sm"
              variant={paused ? "primary" : "default"}
              busy={busy}
              onClick={togglePower}
              aria-label={paused ? "Resume lights" : "Pause lights"}
              // The Play/Pause swap cross-fades with scale and blur (issue #187, rule 8). No
              // label here: the button's own aria-label already says it, so the swap
              // carries no duplicate role="img" landmark.
              icon={
                <IconSwap
                  a={<Pause size={14} weight="fill" aria-hidden="true" />}
                  b={<Play size={14} weight="fill" aria-hidden="true" />}
                  at={paused ? 1 : 0}
                />
              }
            >
              {/* On a phone the row has no room for the words: the button's own label says
                  what it does. */}
              <span className="strip-power-text">
                <Swap labels={["Pause lights", "Resume lights"]} at={paused ? 1 : 0} />
              </span>
            </Button>
          ) : null}
          {onOpenPalette && (
            <IconButton
              label="Open the command palette"
              size="sm"
              icon={<MagnifyingGlass size={16} />}
              onClick={onOpenPalette}
            />
          )}
          {powerError && (
            <FailedKey
              error={powerError.error}
              context={powerError.resume ? "The lights were not resumed:" : "The lights were not paused:"}
              onClose={() => setPowerError(null)}
              onCloseKey={() => {
                setPowerError(null);
                powerKey.current?.focus();
              }}
            />
          )}
        </span>
        </div>
      </div>

      <Popover
        anchor={markRef}
        open={detailsOpen}
        onClose={() => onDetailsOpen(false)}
        label="Status details"
        className={`strip-details ${styles.panel}`}
      >
        <div className="strip-details-head">Details</div>
        <dl className="strip-details-list">
          {/* R10: the now-playing detail leaves the row before its name does, so the popover
              keeps the whole sentence one click from the mark. */}
          <Detail label="Now playing" value={now.detail ? `${nowName} ${now.detail}` : nowName} />
          <Detail label="Frame rate" value={status ? <><AnimatedNumber value={status.fps_measured} decimals={1} /> / <AnimatedNumber value={status.fps_target} /> fps</> : "—"} />
          <Detail label="Frame time" value={status ? <><AnimatedNumber value={status.frame_time_ms} decimals={1} /> ms</> : "—"} />
          <Detail label="Lights" value={status ? (paused ? "paused" : status.parked ? "idle" : "running") : "—"} />
          <Detail label="Devices" value={status ? <><AnimatedNumber value={status.devices_connected} /> connected{(status.devices_total ?? 0) > status.devices_connected ? <> of <AnimatedNumber value={status.devices_total ?? 0} /></> : null}</> : "—"} />
        </dl>
        {/* Each link and what it is doing, so "connecting" is never a mystery. */}
        <ul className="strip-details-links">
          {linkList.map((l) => (
            <li key={l.name} data-tone={l.tone}>
              <span className="strip-details-link-name">{l.name}</span>
              <span className="fig">{l.state}</span>
            </li>
          ))}
        </ul>
        {popoverProblems.length > 0 && (
          <ul className="strip-details-problems">
            {popoverProblems.map((p) => (
              <li
                key={`${p.text}:${p.key ?? ""}`}
                data-tone={p.tone}
                data-fault-key={p.key}
                data-dismissed={p.dismissed ? "true" : undefined}
                data-detail={p.kind === "saved_file_set_aside" && !p.dismissed ? "true" : undefined}
              >
                {p.kind === "saved_file_set_aside" && !p.dismissed ? (
                  <div className="strip-details-note">
                    <div className="strip-details-note-head">
                      <span>{p.text}</span>
                      {p.key && (
                        <Button
                          size="sm"
                          variant="ghost"
                          busy={busyKeys.has(p.key)}
                          onClick={() => void dismissNote(p.key as string)}
                        >
                          Dismiss
                        </Button>
                      )}
                    </div>
                    {p.cause && <p className="strip-details-note-body">{p.cause}</p>}
                    {p.fix && <p className="strip-details-note-body">{p.fix}</p>}
                  </div>
                ) : (
                  <>
                    <span>{p.text}</span>
                    {p.devices && awayNames.length > 0 ? <span>: {awayNames.join(", ")}</span> : null}
                    {p.dismissed && p.key && (
                      <Button
                        size="sm"
                        variant="ghost"
                        busy={busyKeys.has(p.key)}
                        onClick={() => void showAgain(p.key as string)}
                      >
                        Show again
                      </Button>
                    )}
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
        {againError && (
          <ErrorState
            compact
            error={againError.error}
            context={againError.action === "dismiss" ? "The note was not dismissed:" : "The note was not shown again:"}
            next={againError.action === "dismiss" ? "Press Dismiss to retry." : "Press Show again to retry."}
          />
        )}
      </Popover>
    </div>
  );
}

/**
 * A refused Pause or Resume. It floats, so nothing in the strip moves: beside the keys in the bar
 * where there is free room, else under them over the page. It goes on its close key, on Escape and
 * on a press anywhere else.
 */
function FailedKey({
  error,
  context,
  onClose,
  onCloseKey,
}: {
  error: Failure;
  context: string;
  onClose: () => void;
  /** Its own close key, which hands the keyboard back. */
  onCloseKey: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    const controls = el?.parentElement;
    const row = el?.closest(".strip-row");
    if (!el || !controls || !row) return;
    const place = () => {
      // The free room left of the keys: from the last thing drawn in the row to the keys.
      let used = row.getBoundingClientRect().left;
      for (const node of row.querySelectorAll("button, input, h1, span, a")) {
        // A key counts whole; any other box only when it holds no boxes of its own.
        if (controls.contains(node) || (node.tagName !== "BUTTON" && node.children.length > 0)) continue;
        const rect = node.getBoundingClientRect();
        if (rect.width > 0) used = Math.max(used, rect.right);
      }
      const room = Math.floor(controls.getBoundingClientRect().left - used - 24);
      el.dataset.place = room >= ROOM_PX ? "bar" : "below";
      el.style.setProperty("--room", `${room}px`);
      // Below means under the whole strip: a phone's second row of keys stays clear.
      const strip = el.closest(".strip");
      if (strip) el.style.setProperty("--under", `${strip.getBoundingClientRect().bottom - controls.getBoundingClientRect().top}px`);
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  });
  // A layout effect: the line must not be on screen before Escape and a press outside close it.
  useLayoutEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // An open list took this Escape to close itself: the line stays.
      if (event.key !== "Escape" || event.defaultPrevented) return;
      // With the focus on the line's own key, closing drops it: hand it back as the key does.
      if (box.current?.contains(document.activeElement)) onCloseKey();
      else onClose();
    };
    const onPress = (event: PointerEvent) => {
      if (event.target instanceof Node && !box.current?.contains(event.target)) onClose();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onPress);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPress);
    };
  }, [onClose, onCloseKey]);
  return (
    <div className={styles.failed} ref={box}>
      <ErrorState compact error={error} context={context} next="Press the key again." />
      <IconButton label="Dismiss" tip={false} size="sm" icon={<X size={14} weight="bold" />} onClick={onCloseKey} />
    </div>
  );
}

/** The least width the line needs to stand inside the bar. */
const ROOM_PX = 370;

function Detail({ label, value }: { label: string; value: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd className="fig">{value}</dd>
    </>
  );
}
