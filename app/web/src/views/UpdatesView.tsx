"use client";
import { ErrorState } from "@/components/ErrorState";

import { useEffect, useRef, useState } from "react";
import { ArrowRight } from "@phosphor-icons/react";
import { Button, Swap } from "@/components/Button";
import { Field, Panel, StateDot } from "@/components/Panel";
import { Toggle } from "@/components/Toggle";
import { ErrorPanel, LoadFrame } from "@/components/Loading";
import { UpdatesShape } from "@/components/LoadShapes";
import {
  canUpdate,
  openLogsFolder,
  tauriHost,
  updateCancel,
  updateCheckNow,
  updateDismissUpdated,
  updateInstall,
  updateSetAuto,
  updateSkip,
} from "@/lib/host";
import { caught, type Failure } from "@/lib/errors";
import { BUNDLED_RELEASES, whatsNewReleases } from "@/lib/releaseHistory";
import { patchSnap, refreshUpdate, serviceDown, useSnap } from "@/lib/store";
import { cameFromVersion, readSeenVersion, rememberVersion } from "@/lib/updateFrom";
import { sendUpdate } from "@/lib/updateActions";
import { GoBack, GoingBack } from "@/views/updates/GoBack";
import {
  KEY_LABELS,
  cardTitle,
  downloadingLabel,
  fmtChecked,
  isGoingBack,
  isInstalling,
  isSkipped,
  isWorking,
  keyStep,
  slotFill,
  stateLine,
  stateTone,
  uacLine,
  wentBackLine,
} from "@/lib/updateWords";
import type { UpdateState } from "@/proto/UpdateState";
import { BarContextMirror, PageTitle } from "@/shell/PageHeader";
import { WhatsNewHistory, WhatsNewPanel } from "@/views/updates/ReleaseNotes";
import s from "./UpdatesView.module.css";

/** How long the tray has to answer before the page says that it did not. */
export const TRAY_TIMEOUT_MS = 5000;

/**
 * The line after a cancelled download: the version is still on offer, and the Install key starts
 * it again from the beginning (there is no resume).
 */
export function stoppedLine(version: string): string {
  return `Download stopped. ${version} is still on offer; Update now starts it again from the beginning.`;
}

/** The Update now key, the 4 px slot under it that fills from real bytes, and the Button's own busy state while the tray works. */
function UpdateKey({
  u,
  installRef,
  onInstall,
  onCancel,
}: {
  u: UpdateState;
  installRef: React.RefObject<HTMLButtonElement | null>;
  /** The Install press: it clears the stopped line, which a new download replaces. */
  onInstall: () => void;
  onCancel: () => void;
}) {
  const [err, setErr] = useState<Failure | null>(null);
  const step = keyStep(u);
  // Going back has a key and a slot of its own.
  const fill = isGoingBack(u) ? 0 : slotFill(u);
  const busy = isWorking(u);
  const acts = canUpdate();
  const downloading = u.phase.kind === "downloading";
  return (
    <>
      <div className="upd-key">
        <div className={s.keyRow}>
          <Button
            ref={installRef}
            variant="primary"
            busy={busy}
            disabled={!acts || isGoingBack(u)}
            onClick={() => {
              setErr(null);
              onInstall();
              void sendUpdate(updateInstall).then(setErr);
            }}
          >
            <Swap labels={KEY_LABELS} at={step} shown={step === 1 ? downloadingLabel(u) : undefined} />
          </Button>
          {/* Only while downloading: after a stop the key is gone and Install is the one press back. */}
          {downloading && (
            <Button variant="ghost" size="sm" disabled={!acts} onClick={onCancel}>
              Cancel download
            </Button>
          )}
        </div>
        <div
          className="upd-slot"
          role="progressbar"
          aria-label="Update progress"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={fill === null ? undefined : Math.round(fill * 100)}
        >
          <div
            className="upd-slot-fill"
            data-unknown={fill === null ? "true" : undefined}
            style={{ "--p": fill ?? 1 } as React.CSSProperties}
          />
        </div>
      </div>
      {err && <ErrorState compact error={err} />}
    </>
  );
}

/** The state line: as tall as its words. Only what stands under it moves when they wrap. */
function StateLine({ u, stopped, wentBack }: { u: UpdateState; stopped: string | null; wentBack: string | null }) {
  // The notice after going back stands until something runs.
  const notice = isWorking(u) || isGoingBack(u) ? null : wentBack;
  const line = notice ?? stopped ?? stateLine(u);
  const tone = notice ? "ok" : stopped ? "mute" : stateTone(u);
  return (
    <div className="upd-state" role="status" aria-live="polite">
      <StateDot tone={tone}>{line}</StateDot>
    </div>
  );
}

/**
 * The live half of the update card: the key, Cancel download, and the state line. It stays when
 * Update now finds a newer version, so the key keeps the focus (#902).
 */
function UpdateCard({
  u,
  avail,
  wentBack,
}: {
  u: UpdateState;
  avail: NonNullable<UpdateState["available"]>;
  wentBack: string | null;
}) {
  // The version whose download this page stopped. Cleared by the next Install press; another
  // version on offer does not show it.
  const [stoppedFor, setStoppedFor] = useState<string | null>(null);
  const [err, setErr] = useState<Failure | null>(null);
  // After a stop the Cancel key is gone: focus goes to the Install key, the one press that undoes it.
  const installKey = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (stoppedFor !== null) installKey.current?.focus();
  }, [stoppedFor]);

  const cancelDownload = () => {
    setErr(null);
    void updateCancel().then(
      (next) => {
        if (!next) return;
        patchSnap({ update: next });
        if (next.phase.kind === "available" && next.available) setStoppedFor(next.available.version);
      },
      (e: unknown) => setErr(caught(e)),
    );
  };

  const stopped =
    // A skipped version is no longer on offer, so the line would say something false.
    stoppedFor !== null &&
    stoppedFor === avail.version &&
    u.phase.kind === "available" &&
    u.skipped_version !== avail.version
      ? stoppedLine(stoppedFor)
      : null;

  return (
    <>
      <UpdateKey u={u} installRef={installKey} onInstall={() => setStoppedFor(null)} onCancel={cancelDownload} />
      <StateLine u={u} stopped={stopped} wentBack={wentBack} />
      {err && <ErrorState compact error={err} />}
    </>
  );
}

export function UpdatesView() {
  const u = useSnap((s) => s.update);
  const down = useSnap(serviceDown);
  const [err, setErr] = useState<Failure | null>(null);
  const [autoErr, setAutoErr] = useState<Failure | null>(null);
  // The tray has not answered for this long: the page says so, instead of waiting for good.
  const [silent, setSilent] = useState(false);
  // How many times the page has asked the tray. Every ask gets its own deadline: a Try again
  // must end in an answer or in the error again, never in a placeholder that waits for good.
  const [asked, setAsked] = useState(0);
  // The notes of the release that was installed, captured when the page opened — and again once
  // the dismiss lands, for the release that filled in late — so they stay readable for the visit
  // while the visit itself counts as seen.
  const [seenNotes, setSeenNotes] = useState<UpdateState["updated_to"]>(() => u?.updated_to ?? null);
  // The tray clones updated_to on every state push; the dismiss is sent once per release once
  // the tray confirms it, and tried again on the next push after a failure (#926).
  const dismissedFor = useRef<string | null>(null);
  const dismissingFor = useRef<string | null>(null);
  // The same for the notice after going back: kept for the visit, dismissed once.
  const [wentBackTo, setWentBackTo] = useState<string | null>(() => u?.went_back_to ?? null);

  // The version this build replaced (#595): the one the editor last ran at, remembered across a
  // restart, since the tray's state names only the version running and the one installed. Read
  // once, kept for the visit, so What's new can list the releases an update skipped. A missing
  // memory (first run, storage refused) leaves the page exactly as it was.
  const [cameFrom, setCameFrom] = useState<string | null>(null);
  const seenVersion = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    const current = u?.current_version;
    if (!current) return;
    if (seenVersion.current === undefined) seenVersion.current = readSeenVersion();
    const from = cameFromVersion(seenVersion.current, current);
    if (from) setCameFrom(from);
    rememberVersion(current);
    seenVersion.current = current;
  }, [u?.current_version]);

  // Opening What's new counts as seen: this page dismisses `updated_to` through the same command
  // the banner's × sends, so the marker stays gone. The notes stay on screen for the visit.
  useEffect(() => {
    const to = u?.updated_to ?? null;
    if (!to || dismissedFor.current === to.version || dismissingFor.current === to.version) return;
    dismissingFor.current = to.version;
    const version = to.version;
    void sendUpdate(updateDismissUpdated).then((failure) => {
      if (dismissingFor.current === version) dismissingFor.current = null;
      if (failure) return;
      dismissedFor.current = version;
      setSeenNotes((cur) => (cur?.version === version ? cur : to));
    });
  }, [u]);

  useEffect(() => {
    const to = u?.went_back_to ?? null;
    if (!to || dismissedFor.current === to || dismissingFor.current === to) return;
    dismissingFor.current = to;
    void sendUpdate(updateDismissUpdated).then((failure) => {
      if (dismissingFor.current === to) dismissingFor.current = null;
      if (failure) return;
      dismissedFor.current = to;
      setWentBackTo(to);
    });
  }, [u]);

  useEffect(() => {
    if (u) return;
    const timer = setTimeout(() => setSilent(true), TRAY_TIMEOUT_MS);
    return () => clearTimeout(timer);
  }, [u, asked]);

  if (!u) {
    return (
      <div className="rd-page rd-updates">
        <PageTitle title="Updates" />
        <BarContextMirror className="fig">Version not read yet</BarContextMirror>
        {/* The state comes from the tray, not the daemon: there is no error to show while the tray
            is still answering. When it stays quiet the page says so and offers a way to ask again. */}
        <LoadFrame
          state={silent ? "error" : "loading"}
          shape={<UpdatesShape />}
          label="Reading the update state"
          error={
            <ErrorPanel
              title="No answer from the tray"
              summary="The tray app did not answer. Start it, then try again."
              onRetry={() => {
                setSilent(false);
                setAsked((n) => n + 1);
                void refreshUpdate();
              }}
            />
          }
        />
      </div>
    );
  }

  const avail = u.available;
  const notesOf = avail ?? u.updated_to ?? seenNotes;
  // What's new covers the whole move: from the running version up to the one offered, or, after
  // an install, from the remembered previous version up to the running one (#595).
  const from = avail ? u.current_version : cameFrom;
  const to = avail ? avail.version : u.current_version;
  const history = whatsNewReleases(
    from,
    to,
    BUNDLED_RELEASES,
    notesOf ? { version: notesOf.version, date: notesOf.pub_date ?? null, notes: notesOf.notes } : null,
  );
  const acts = canUpdate();
  // Skip works during a check: it calls off the install Update now would start (#902).
  const busy = isInstalling(u);
  const goingBack = isGoingBack(u);
  const backTo = u.went_back_to ?? wentBackTo;
  const wentBack = backTo ? wentBackLine(backTo, u.skipped_version) : null;

  return (
    <div className="rd-page rd-updates">
      <PageTitle
        title="Updates"
        context={
          <span className="fig">
            {u.current_version}
            {avail && (
              <>
                {" "}
                <ArrowRight size={12} className="upd-arrow" aria-hidden="true" /> {avail.version}
              </>
            )}
          </span>
        }
      />
      <BarContextMirror className="fig">
        {u.current_version}
        {avail ? ` → ${avail.version}` : ""}
      </BarContextMirror>

      {/* The notes column is the pane that scrolls when the notes run past the window (R1, #124); the update card stays in view. */}
      <div className="settings-grid rd-updates-grid">
        <div className="stack">
          {avail ? (
            <Panel title={`canvas-rgb ${avail.version}`}>
              <UpdateCard u={u} avail={avail} wentBack={wentBack} />
              <p className="upd-uac">{uacLine(avail.version)}</p>
              <div className="row-wrap upd-more">
                {!isSkipped(u) && (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy || goingBack || !acts}
                    onClick={() => {
                      setErr(null);
                      void sendUpdate(updateSkip).then(setErr);
                    }}
                  >
                    Skip this version
                  </Button>
                )}
                {/* Why the Skip key is off, beside it: a disabled key with no reason is the
                    finding (settings-help-A/F14). "Tray app only" below covers the other case. */}
                {/* The last line of the card, so it moves nothing when it arrives. */}
                {!isSkipped(u) && busy && acts && (
                  <span className="mute upd-note upd-note-line">Skip is off while the update runs.</span>
                )}
                {isSkipped(u) && !wentBack && <span className="mute upd-note">{avail.version} is skipped. Update now still works.</span>}
                {u.phase.kind === "install_failed" && (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={tauriHost() === null}
                    onClick={() => {
                      setErr(null);
                      openLogsFolder().catch((e: unknown) => setErr(caught(e)));
                    }}
                  >
                    Open logs folder
                  </Button>
                )}
                {(!acts || (u.phase.kind === "install_failed" && tauriHost() === null)) && (
                  <span className="mute upd-note">Tray app only</span>
                )}
                <GoBack u={u} />
              </div>
              <GoingBack u={u} />
              {err && <ErrorState compact error={err} />}
            </Panel>
          ) : (
            <Panel title={cardTitle(u)}>
              <StateLine u={u} stopped={null} wentBack={wentBack} />
              <div className="row-wrap upd-more">
                <Button
                  busy={u.phase.kind === "checking"}
                  disabled={isInstalling(u) || goingBack || !acts}
                  onClick={() => {
                    setErr(null);
                    void sendUpdate(updateCheckNow).then(setErr);
                  }}
                >
                  {u.phase.kind === "check_failed" ? "Try again" : "Check now"}
                </Button>
                <span className="mute upd-note">
                  {acts ? `Last checked ${fmtChecked(u.last_check)}` : "Tray app only"}
                </span>
                <GoBack u={u} />
              </div>
              <GoingBack u={u} />
              {err && <ErrorState compact error={err} />}
            </Panel>
          )}
          {/* The switch lives in Settings, which cannot open while the background service is down;
              the tray still checks then, so it is here too (#1087). */}
          {down && acts && (
            <Panel title="Automatic check">
              <Field label="Check automatically" hint="At start, then once a day">
                <Toggle
                  label="Check for updates automatically"
                  checked={u.auto_check}
                  onChange={(v) => {
                    setAutoErr(null);
                    void sendUpdate(() => updateSetAuto(v)).then(setAutoErr);
                  }}
                />
              </Field>
              {autoErr && <ErrorState compact error={autoErr} />}
            </Panel>
          )}
        </div>

        <div className="stack rd-updates-notes">
          {history.length > 0 ? (
            <WhatsNewHistory releases={history} />
          ) : (
            notesOf && (
              <WhatsNewPanel version={notesOf.version} date={notesOf.pub_date} notes={notesOf.notes} />
            )
          )}
        </div>
      </div>
    </div>
  );
}
