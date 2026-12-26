"use client";
import { scrollFocus } from "@/lib/scrollFocus";
import { ErrorState } from "@/components/ErrorState";
import { StaleNotice } from "@/components/StaleNotice";

import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { DownloadSimple, FolderOpen, Info, Lifebuoy, UploadSimple } from "@phosphor-icons/react";
import { Button, ButtonLink, FileButton } from "@/components/Button";
import { ColorField } from "@/components/ColorField";
import { LeavePrompt } from "@/components/LeavePrompt";
import { Field, Panel, StateDot } from "@/components/Panel";
import { Segmented } from "@/components/Segmented";
import { InlineSkeleton } from "@/components/Skeleton";
import { Toggle } from "@/components/Toggle";
import { NumberField } from "@/components/NumberField";
import { Slider } from "@/components/Slider";
import { notify } from "@/components/Notify";
import { useFocusTrap } from "@/components/useFocusTrap";
import { api } from "@/lib/endpoints";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { caught, type Failure } from "@/lib/errors";
import { CONFLICT_MESSAGE, removedMessage, staleWriteOf } from "@/lib/staleWrite";
import { exportConfig, importConfigFile } from "@/lib/config-transfer";
import { openLogsFolder, tauriHost } from "@/lib/host";
import { SLOW_POLL_MS, getSnap, patchSnap, refreshAll, refreshSettings, retrySettings, useSnap } from "@/lib/store";
import { fmt1 } from "@/lib/format";
import { ErrorPanel, LoadFrame } from "@/components/Loading";
import { SettingsShape } from "@/components/LoadShapes";
import {
  applyMotion,
  applyTheme,
  readMotion,
  readTheme,
  type MotionPref,
  type Theme,
} from "@/shell/prefs";
import type { Settings } from "@/proto/Settings";
import { UpdatesPanel } from "./UpdatesPanel";
import { AudioSourcePanel } from "./AudioSourcePanel";
import { PageTitle } from "@/shell/PageHeader";

const CHANGE_NOT_SAVED = "Your change was not saved: the settings changed again in another window. Make the change again.";

export function SettingsView() {
  const settings = useSnap((s) => s.settings);
  const settingsError = useSnap((s) => s.settingsError);
  // A load that is in flight after a Try again: the frame shows its placeholder until it ends.
  const retrying = useSnap((s) => s.pending.includes("settings"));
  const status = useSnap((s) => s.status);
  const [fps, setFps] = useState<number | null>(null);
  const [warmth, setWarmth] = useState<number | null>(null);
  // One error slot per card (#736): a failure is read beside the control that failed it,
  // never in the unrelated Setup card.
  const [err, setErr] = useState<Failure | null>(null);
  const [renderErr, setRenderErr] = useState<Failure | null>(null);
  const [lockErr, setLockErr] = useState<Failure | null>(null);
  const [versionErr, setVersionErr] = useState<Failure | null>(null);
  const savePlace = useInlinePlace();
  const [note, setNote] = useState<{ tone: "ok" | "warn"; text: string } | null>(null);
  const [saved, setSaved] = useState(false);
  /** Settings writes go one at a time, so each names the revision the one before returned (#473). */
  const writes = useRef<Promise<unknown>>(Promise.resolve());
  const savedTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (savedTimer.current) clearTimeout(savedTimer.current);
    },
    [],
  );
  const [theme, setTheme] = useState<Theme>(() => readTheme());
  const [motion, setMotion] = useState<MotionPref>(() => readMotion());
  const [bootDraft, setBootDraft] = useState<string | null>(null);
  const [pendingImport, setPendingImport] = useState<File | null>(null);
  const importBtnRef = useRef<HTMLButtonElement | null>(null);
  const importPromptRef = useRef<HTMLDivElement | null>(null);
  const cancelImport = useCallback(() => {
    setPendingImport(null);
    importBtnRef.current?.focus({ preventScroll: true });
  }, []);
  useFocusTrap({ panelRef: importPromptRef, onEscape: cancelImport, enabled: pendingImport !== null });
  const inTray = tauriHost() !== null;

  if (!settings) {
    return (
      <div className="rd-page rd-settings">
        <PageTitle title="Settings" />
        <LoadFrame
          state={retrying ? "loading" : settingsError ? "error" : "loading"}
          shape={<SettingsShape />}
          label="Reading the settings"
          error={
            <ErrorPanel
              title="The settings could not be read"
              summary="canvas-rgb could not read the settings. Nothing was changed."
              error={settingsError}
              onRetry={() => void retrySettings()}
            />
          }
        />
      </div>
    );
  }

  const shownFps = fps ?? settings.fps;
  const shownWarmth = warmth ?? settings.warmth;

  // The quiet saved marker (#740): the line says changes save automatically, and flashes
  // "Saved" in the same place when a save lands. The line itself never goes away - only
  // the emphasis does, and briefly: well under the two seconds at which a timer becomes
  // a message's own dismissal clock (the toast guard's threshold).
  const flashSaved = () => {
    setSaved(true);
    if (savedTimer.current) clearTimeout(savedTimer.current);
    savedTimer.current = setTimeout(() => setSaved(false), 1200);
  };

  const save = (patch: Partial<Settings>, failError: Dispatch<SetStateAction<Failure | null>> = setErr) => {
    failError(null);
    setNote(null);
    // The control moves at once; the write waits for the ones before it, then puts this change on
    // whatever they left.
    const shown = getSnap().settings;
    if (!shown) return Promise.resolve();
    patchSnap({ settings: { ...shown, ...patch } });
    const run = writes.current.then(() => write(patch, failError));
    writes.current = run.catch(() => undefined);
    return run;
  };

  const write = async (patch: Partial<Settings>, failError: Dispatch<SetStateAction<Failure | null>>) => {
    // The document as the store holds it, with its `rev` (#473): the save names the revision the
    // page is showing, so another window's save is refused instead of overwritten.
    const base = getSnap().settings;
    if (!base) return;
    const next: Settings = { ...base, ...patch };
    patchSnap({ settings: next });
    try {
      const savedDoc = await api.putSettings(next, base.rev);
      patchSnap({ settings: savedDoc });
      flashSaved();
      await refreshSettings();
    } catch (e) {
      const stale = staleWriteOf<Settings>(e);
      if (stale) {
        // Another window saved the settings first. The daemon's document is taken as they are
        // now, and the change just made is put on top of it once, the way the scenes page puts
        // its unsent changes on the scene that won: both windows' changes survive.
        // The note about the other window is said only when the change lands on top of theirs; a
        // change that is not saved stands beside its controls, and is not said twice.
        const lost = `${removedMessage("settings document")}. Your change was not saved.`;
        if (!stale.current) savePlace(undefined, lost, () => failError(lost));
        if (stale.current) {
          patchSnap({ settings: stale.current });
          try {
            const retried = await api.putSettings({ ...stale.current, ...patch }, stale.current.rev);
            patchSnap({ settings: retried });
            flashSaved();
            notify(CONFLICT_MESSAGE, "down");
          } catch (again) {
            // The second save failed too: the change is not saved, and the page says so beside
            // the controls, which sit on the value that is stored.
            failError(staleWriteOf<Settings>(again) ? CHANGE_NOT_SAVED : caught(again));
          }
        }
        await refreshSettings();
        return;
      }
      failError(caught(e));
      await refreshSettings();
    }
  };

  const commitFps = async (v: number) => {
    // The settings route is where the frame rate lives now (#310: the layout's render route is
    // gone, and the scene's scale and sampling are fixed). `save` shows a refusal here, in
    // Rendering, and puts the control back on the daemon's value (#736).
    setFps(null);
    await save({ fps: v }, setRenderErr);
  };

  const commitWarmth = async (v: number) => {
    setRenderErr(null);
    try {
      const out = await api.patchOutput({ power: null, brightness: null, warmth: v });
      const cur = getSnap().settings;
      if (cur) patchSnap({ settings: { ...cur, warmth: out.warmth } });
      setWarmth(null);
      flashSaved();
      await refreshSettings();
    } catch (e) {
      setWarmth(null);
      setRenderErr(caught(e));
    }
  };

  const doExport = async () => {
    setErr(null);
    setNote(null);
    try {
      const name = await exportConfig();
      setNote({ tone: "ok", text: `Downloaded ${name}` });
    } catch (e) {
      setErr(caught(e));
    }
  };

  const doImport = async (file: File) => {
    setErr(null);
    setNote(null);
    try {
      const { fans } = await importConfigFile(file);
      // The bundle carries every saved document (#733): the note says so, without
      // pretending to list what an import replaces. The fans are the one part that can stay (#862).
      setNote(
        fans.restored
          ? { tone: "ok", text: `Imported ${file.name}. Everything in it replaced what was here, your fan profiles too.` }
          : {
              tone: "warn",
              text: `Imported ${file.name}. Your fans stayed as they were: ${fans.reason ?? "the fan service gave no reason"}.`,
            },
      );
      await refreshAll();
    } catch (e) {
      setErr(caught(e));
    }
  };

  return (
    <div className="rd-page rd-settings">
      <PageTitle title="Settings" />

      {/* A refresh that failed after the settings were read does not take the page away: the
          settings stay and the page says they may be old. */}
      <StaleNotice
        area="settings"
        message="The settings may be out of date."
        error={settingsError}
        everyMs={SLOW_POLL_MS}
        onRetry={() => void retrySettings()}
      />

      {/* Every control here saves on change; the line says so, and flashes "Saved" when a
          save lands (#740). It always takes its line, so nothing moves when it changes. */}
      <p className="mute" role="status" style={{ fontSize: "var(--t14)", margin: "0 0 var(--s2)" }}>
        {saved ? "Saved" : "Changes save automatically"}
      </p>

      {/* The pane the panels scroll in when the window is too short for them (R1). */}
      <div className="rd-settings-scroll" ref={scrollFocus} role="region" aria-label="Settings panels">
      <div className="rd-settings-grid">
          <Panel title="Rendering">
            <Field
              label="Frame rate"
              hint={<span className="fig" aria-busy={!status || undefined}>{status ? fmt1(status.fps_measured) : <InlineSkeleton width="4ch" />} fps measured</span>}
            >
              <span className="row-wrap field-slider">
                <Slider
                  label="Frame rate"
                  min={10}
                  max={60}
                  value={shownFps}
                  onChange={setFps}
                  onCommit={commitFps}
                />
                <NumberField label="Frame rate value" min={10} max={60} value={shownFps} unit="fps" onCommit={commitFps} />
              </span>
            </Field>
            {/* No Brightness row (#756): the shell's fader is the one home for output
                brightness, on every screen. Warmth stays: it is a rendering preference. */}
            <Field label="Warmth">
              <span className="row-wrap field-slider">
                <Slider
                  label="Warmth"
                  min={1800}
                  max={6500}
                  step={100}
                  value={shownWarmth}
                  onChange={setWarmth}
                  onCommit={commitWarmth}
                />
                <NumberField label="Warmth value" min={1800} max={6500} step={100} value={shownWarmth} unit="K" onCommit={commitWarmth} />
                {shownWarmth === 6500 && <span className="unit">Off</span>}
              </span>
            </Field>
            {renderErr && <ErrorState compact error={renderErr} style={{ marginTop: "var(--s2)" }} />}
          </Panel>

          {/* Audio source sits under Rendering: both are what the effects draw from, and the
              columns balance by it. The left column then reads Rendering, Audio source,
              Appearance; the right one the system's: Lock and quit, Setup, Version (#294). */}
          <AudioSourcePanel />

          <Panel title="Appearance">
            <Field label="Theme">
              <Segmented<Theme>
                label="Theme"
                value={theme}
                options={[
                  { value: "dark", label: "Dark" },
                  { value: "light", label: "Light" },
                  { value: "system", label: "System" },
                ]}
                onChange={(t) => {
                  setTheme(t);
                  applyTheme(t);
                  flashSaved();
                }}
              />
            </Field>
            <Field label="Motion">
              <Segmented<MotionPref>
                label="Interface motion"
                value={motion}
                options={[
                  { value: "full", label: "Full" },
                  { value: "reduced", label: "Reduced" },
                ]}
                onChange={(m) => {
                  setMotion(m);
                  applyMotion(m);
                  flashSaved();
                }}
              />
            </Field>
          </Panel>

          <Panel title="Lock and quit">
            <Field label="Black on lock">
              <Toggle
                label="Black on lock and monitors off"
                checked={settings.black_on_lock}
                onChange={(v) => void save({ black_on_lock: v }, setLockErr)}
              />
            </Field>
            <Field label="On quit">
              <Segmented<"black" | "leave_last_frame">
                label="On quit"
                value={settings.on_quit}
                options={[
                  { value: "black", label: "Black" },
                  { value: "leave_last_frame", label: "Leave last frame" },
                ]}
                onChange={(v) => void save({ on_quit: v }, setLockErr)}
              />
            </Field>
            <Field label="Boot color">
              <span className="row-wrap">
                <ColorField
                  label="Boot color"
                  value={bootDraft ?? settings.boot_color ?? ""}
                  noneLabel="None"
                  onChange={setBootDraft}
                  onCommit={(hex) => {
                    setBootDraft(null);
                    if (hex !== settings.boot_color) void save({ boot_color: hex }, setLockErr);
                  }}
                />
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={settings.boot_color === null}
                  title={settings.boot_color === null ? "No color to clear" : undefined}
                  onClick={() => {
                    // Back to None at once (#745): no picked draft survives a Clear.
                    setBootDraft(null);
                    void save({ boot_color: null }, setLockErr);
                  }}
                >
                  Clear
                </Button>
                {settings.boot_color === null && (
                  <span className="mute" style={{ fontSize: "var(--t14)" }}>
                    No color set
                  </span>
                )}
              </span>
            </Field>
            {lockErr && <ErrorState compact error={lockErr} style={{ marginTop: "var(--s2)" }} />}
          </Panel>

          <Panel title="Setup">
            {/* The bundle carries settings, scenes, effects, layouts and fans (#733), so
                the buttons name the whole scope, not settings alone. */}
            <Field label="Export everything">
              <Button icon={<DownloadSimple size={16} />} onClick={() => void doExport()}>
                Export everything
              </Button>
            </Field>
            <Field label="Import everything">
              {/* Deliberate exception to the undo-instead-of-asking rule from #737: importing
                  replaces the whole setup with no in-app undo, so ask first (#911). */}
              <FileButton ref={importBtnRef} accept="application/json,.json" icon={<UploadSimple size={16} />} onFile={setPendingImport}>
                Import everything
              </FileButton>
            </Field>
            {note && (
              <span role="status">
                <StateDot tone={note.tone}>{note.text}</StateDot>
              </span>
            )}
            {err && <ErrorState compact error={err} style={{ marginTop: "var(--s2)" }} />}
          </Panel>

          <Panel title="Version" actions={<span className="fig rd-version" aria-busy={!status || undefined}>{status ? status.version : <InlineSkeleton width="8ch" />}</span>}>
            <UpdatesPanel />
            <div className="row-wrap" style={{ marginTop: "var(--s3)" }}>
              <ButtonLink href="/credits/" icon={<Info size={16} />}>
                Credits
              </ButtonLink>
              <ButtonLink href="/help/" icon={<Lifebuoy size={16} />}>
                {"Help and About"}
              </ButtonLink>
              <Button
                icon={<FolderOpen size={16} />}
                disabled={!inTray}
                onClick={() => {
                  setVersionErr(null);
                  openLogsFolder().catch((e: unknown) => setVersionErr(caught(e)));
                }}
              >
                Open logs folder
              </Button>
              {!inTray && <span className="mute" style={{ fontSize: "var(--t14)" }}>Tray app only</span>}
            </div>
            {versionErr && <ErrorState compact error={versionErr} style={{ marginTop: "var(--s2)" }} />}
          </Panel>
      </div>
      </div>
      {pendingImport && (
        <LeavePrompt
          promptRef={importPromptRef}
          words={{
            name: "Import everything",
            title: "Replace your setup?",
            body: `Importing ${pendingImport.name} replaces your scenes, lights, zone sizes, stacks, patterns, displays, effect presets and general settings, even where the file has none. Fan profiles change only if the file includes them. Installed effects and your audio source stay. Your current files are copied to the backups folder first.`,
            discard: { label: "Replace setup", letter: "r" },
            keep: { label: "Cancel", letter: "c" },
          }}
          onKeepEditing={cancelImport}
          onDiscard={() => {
            const file = pendingImport;
            setPendingImport(null);
            importBtnRef.current?.focus({ preventScroll: true });
            void doImport(file);
          }}
        />
      )}
    </div>
  );
}
