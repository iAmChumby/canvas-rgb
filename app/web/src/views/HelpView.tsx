"use client";

import { Fragment, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  ArrowSquareOut,
  BookOpen,
  Check,
  Copy,
  GithubLogo,
  Question,
  ShieldCheck,
  Star,
  type Icon,
} from "@phosphor-icons/react";
import { Button, ButtonLink } from "@/components/Button";
import { DeviceChecklist } from "@/components/DeviceChecklist";
import { FoundHardware } from "@/components/FoundHardware";
import { BrandMark, Wordmark } from "@/components/BrandMark";
import { DiagnosticsPanel } from "@/components/DiagnosticsPanel";
import { ErrorState } from "@/components/ErrorState";
import { LicenceDisclosure } from "@/components/LicenceDisclosure";
import { RawLogsPanel } from "@/components/RawLogsPanel";
import { ReportIssue } from "@/components/ReportIssue";
import { TroubleshootPanel } from "@/components/TroubleshootPanel";
import { Panel, StateDot } from "@/components/Panel";
import { Receipt } from "@/components/Receipt";
import { InlineSkeleton } from "@/components/Skeleton";
import { api } from "@/lib/endpoints";
import { useClipboardCopy } from "@/lib/clipboard";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { caught, type Failure } from "@/lib/errors";
import { isDemo, openExternal, reportPrefill } from "@/lib/host";
import { useSnap } from "@/lib/store";
import { settingsStatus } from "@/lib/updateWords";
import { PageTitle } from "@/shell/PageHeader";
import { RESTART_WAIT_MS, SafeStartBanner } from "@/shell/GlobalBanners";
import { SetupHelpRow } from "@/views/setup/SetupHelpRow";
import s from "./HelpView.module.css";
import type { About } from "@/proto/About";
import type { AboutReport } from "@/proto/AboutReport";
import type { LastExit } from "@/proto/LastExit";

// Two sets of pages on the site, each key saying what it is (#748): the plain guides for a
// person's question (#1132), and the developer material.
const SITE_GUIDES = "https://iamchumby.github.io/canvas-rgb/guides/";
const SITE_DOCS = "https://iamchumby.github.io/canvas-rgb/docs/";
const SOURCE = "https://github.com/iAmChumby/canvas-rgb";
const PRIVACY = "https://github.com/iAmChumby/canvas-rgb/blob/main/docs/privacy.md";
const CREDITS = "/credits/";

/** Ready-to-copy instructions for pointing an AI agent at canvas-rgb safely (#1167). */
export const AGENT_PROMPT = [
  "Work with canvas-rgb on this PC through the `canvas-rgb` command line. Start with `canvas-rgb --help` and `canvas-rgb status`, and read the guide files in canvas-rgb's install folder under `skills\\` (or online at https://iamchumby.github.io/canvas-rgb/llms.txt).",
  "",
  "Rules to follow:",
  "- Never read the api-token file, and never call the local API directly. The command line handles both.",
  "- Never post, comment, or open an issue on GitHub without my OK. Show me a draft first.",
  "- Ask me before switching live lights (`scenes set`, `effects activate`, `effects draft set`, `effects draft clear`, `output`, `lights flash`, `devices identify`, `devices driver`, `chains setup`), and put back what I had when you finish.",
  "- Ask me before changing fans (`fans set`, `fans profile`, `fans hot`, `fans availability`, `fans gpu-without-board`, or `fans profile-save` over the active profile).",
  "- Never start or answer the fan test (`fans test`). Only I can hear and see the fans. `fans test cancel` is safe.",
  "- Ask me before changing app settings or saved items that apply right away with no undo (`settings set`, `devices zone`, `devices white-balance`, `lights edit`, `lights delete`, `scenes group`, `scenes order`, `scenes rename`, `effects defaults`, `effects edit`, `effects favorite`, `chains setup`, `displays set`, `displays value`, `displays delete`, `peripherals set`, `peripherals access`, `peripherals create-profile`, `audio set`, `config import`, `faults`, `setup`). Read the old value first so you can put it back.",
  "- Ask me before stopping, restarting, updating, or rolling back canvas-rgb (`quit`, `safe-start`, `update`, `rollback`). `rollback --dry-run` only checks and is safe to run.",
  "- Ask me before running `devices list --rescan`, `audio test start --listen` (end it with `audio test stop`), or `diag fail-sensor` (clear it with `diag fail-sensor <source> --clear`). Use `peripherals show --fresh` only when the held values are in doubt.",
  "- Pass one `--run <run>` id when creating, saving, importing, or deleting items, run `--dry-run` first where offered, and use `--force` only when I say so.",
].join("\n");

/** A value the daemon did not send reads as unknown; no row is hidden and nothing is invented. */
function shown(value: string | null | undefined): string {
  return value ?? "unknown";
}

const LINK_FAILED = "The link could not be opened in your browser. Press it again.";

/** The enum's wire text is not a sentence (#574). */
function lastExitWords(exit: LastExit | null | undefined): string {
  if (exit === "clean") return "ended normally";
  if (exit === "planned") return "stopped by Windows or an update";
  if (exit === "unclean") return "closed unexpectedly";
  if (exit === "startup_failure") return "couldn't start";
  return "unknown";
}

function IdentityRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="help-fact">
      <span className="help-fact-label">{label}</span>
      <span className="help-fact-value fig" aria-busy={children === undefined || undefined}>
        {children ?? <InlineSkeleton width="12ch" />}
      </span>
    </div>
  );
}

/**
 * `Help and About` (#574). The identity and the receipt sit on the left, the keys on the right at
 * 1440; at phone width the keys become full-width rows and the receipt wraps. Everything that can
 * arrive late reserves its room, so a status poll never moves a row.
 */
export function HelpView() {
  const [about, setAbout] = useState<About | null>(null);
  const [report, setReport] = useState<AboutReport | null>(null);
  // The caught failure itself, not a boolean: the card names the real cause (F20).
  const [failure, setFailure] = useState<Failure | null>(null);
  const clipboard = useClipboardCopy();
  const agentClipboard = useClipboardCopy();
  const [agentPromptOpen, setAgentPromptOpen] = useState(false);
  const [linkFailed, setLinkFailed] = useState(false);
  const linkPlace = useInlinePlace();
  // An address outside the app is opened by the OS, never fetched by the editor.
  const openAway = (href: string) => {
    setLinkFailed(false);
    void openExternal(href).catch(() => linkPlace(undefined, LINK_FAILED, () => setLinkFailed(true)));
  };
  // The tray's facts, for Report issue when canvas-rgb's own report cannot be read (#1141).
  const [trayReport, setTrayReport] = useState<AboutReport | null>(null);
  const textRef = useRef<string | null>(null);
  const live = useRef(true);
  const update = useSnap((s) => s.update);
  const status = update ? settingsStatus(update) : null;
  const snap = useSnap((s) => s.status);
  const safe = snap?.safe_start?.active ?? false;
  // A mode change is not over when the request returns: the service restarts canvas-rgb, so the
  // key stays busy until the status shows the new mode or the wait runs out (F16).
  const [asked, setAsked] = useState<{ mode: "normal" | "safe"; safeAtAsk: boolean } | null>(null);
  const [stalled, setStalled] = useState(false);
  const [modeFailure, setModeFailure] = useState<"normal" | "safe" | null>(null);
  // The wait is over for good once a status that was read shows the other mode: a later change
  // of mode, with no press, is not this page's restart, and a late success takes the stalled
  // card away. A status that is missing (canvas-rgb is mid-restart) says nothing either way.
  if (asked !== null && snap != null && safe !== asked.safeAtAsk) {
    setAsked(null);
    setStalled(false);
  }
  const restarting = asked !== null && !stalled;

  useEffect(() => {
    if (!restarting) return;
    const timer = setTimeout(() => setStalled(true), RESTART_WAIT_MS);
    return () => clearTimeout(timer);
  }, [restarting]);

  const setMode = async (mode: "normal" | "safe") => {
    setModeFailure(null);
    setStalled(false);
    setAsked({ mode, safeAtAsk: safe });
    try {
      await api.setSafeStart(mode);
      // Nothing is claimed here: the wait ends when the status shows the new mode.
    } catch {
      // The raw rejection can name a route or an address: it is never the person's copy (F15).
      setAsked(null);
      setModeFailure(mode);
    }
  };

  const modeProblem =
    modeFailure !== null
      ? {
          mode: modeFailure,
          message: modeFailure === "safe" ? "Safe start could not be started." : "Normal mode could not be started.",
          hint: "Restart the tray app and try again.",
        }
      : stalled && asked !== null
        ? { mode: asked.mode, message: "canvas-rgb did not restart.", hint: "Try again." }
        : null;

  // Once per visit: neither the status poll nor a re-render asks again. Retry asks on purpose.
  // A preview has no tray and no facts of this PC: asking would answer with an error, so leave
  // both null and let the page say what is available instead (#579).
  const preview = isDemo();
  const load = useCallback(() => {
    if (isDemo()) return;
    void Promise.all([api.about(), api.aboutReport()])
      .then(([a, r]) => {
        if (!live.current) return;
        textRef.current = r.markdown;
        setAbout(a);
        setReport(r);
      })
      .catch((e: unknown) => {
        if (live.current) setFailure(caught(e));
        void reportPrefill()
          .then((facts) => live.current && setTrayReport({ markdown: "", ...facts }))
          .catch(() => {});
      });
  }, []);


  // An error's Save diagnostics link lands on the panel, which is below the fold.
  useEffect(() => {
    if (window.location.hash !== "#diag-panel" && window.location.hash !== "#found-hardware") return;
    document.getElementById(window.location.hash.slice(1))?.scrollIntoView({ block: "start" });
  }, []);

  useEffect(() => {
    live.current = true;
    load();
    return () => {
      live.current = false;
    };
  }, [load]);

  const receipt = report?.markdown ?? "";
  // A connected page must not blame a stopped canvas-rgb for a read that failed (F20).
  const readHint = snap
    ? "Try again, or copy the error for a report."
    : "Check that canvas-rgb is running, then try again.";

  const copy = async () => {
    const text = textRef.current;
    if (text === null) return;
    await clipboard.copy(text);
  };

  return (
    <div className="rd-page rd-help">
      <PageTitle title="Help and About" />
      <div className="help-scroll">
        <div className="help-grid">
          {/* First: a person who came here with a problem starts here (#1140). */}
          <Panel title="Fix a problem" className="help-fix">
            <TroubleshootPanel takesLinks />
          </Panel>
          <div className="help-main">
            <Panel className="help-hero">
              <div className="help-brand">
                <BrandMark size={26} />
                <Wordmark />
              </div>
              <p className="help-hero-note">
                {preview ? "Sample data: this PC's identity stays in the tray." : "Facts from canvas-rgb on this PC."}
              </p>
              {preview ? (
                <p className={s.info}>Identity and the system report are available in the tray app only.</p>
              ) : failure ? (
                <ErrorState
                  message="Identity and the system report could not be read."
                  error={failure}
                  hint={readHint}
                  onRetry={() => {
                    setFailure(null);
                    load();
                  }}
                />
              ) : (
                <div className="help-facts">
                  <IdentityRow label="Version">{about ? shown(about.version) : undefined}</IdentityRow>
                  <IdentityRow label="Commit">{about ? shown(about.commit) : undefined}</IdentityRow>
                  <IdentityRow label="Built">{about ? shown(about.build_date) : undefined}</IdentityRow>
                  <IdentityRow label="Windows">{about ? shown(about.os) : undefined}</IdentityRow>
                  <IdentityRow label="Background service">
                    {about
                      ? about.service_version ?? "not collected: the service has not answered"
                      : undefined}
                  </IdentityRow>
                  <IdentityRow label="Last run">
                    {about
                      ? about.last_exit === null
                        ? "not collected: the service has not reported a last run"
                        : lastExitWords(about.last_exit)
                      : undefined}
                  </IdentityRow>
                  <IdentityRow label="Safe start">
                    {snap === null ? undefined : safe ? "on" : "off"}
                  </IdentityRow>
                  <div className="help-fact">
                    <span className="help-fact-label">Updates</span>
                    <span className="help-fact-value" aria-busy={update === null || undefined}>
                      {status ? (
                        <StateDot tone={status.tone}>{status.text}</StateDot>
                      ) : (
                        <InlineSkeleton width="12ch" />
                      )}
                    </span>
                  </div>
                </div>
              )}
              <div className="help-hero-link row-wrap">
                <Button
                  icon={<ShieldCheck size={16} />}
                  busy={restarting}
                  onClick={() => void setMode(safe ? "normal" : "safe")}
                >
                  {safe ? "Restart canvas-rgb normally" : "Restart canvas-rgb in safe start"}
                </Button>
                <ButtonLink href="/updates/" size="sm">
                  Release notes for this version
                </ButtonLink>
                <span className={s.modeNote} aria-live="polite">
                  {restarting
                    ? asked?.mode === "safe"
                      ? "Restarting in safe start…"
                      : "Restarting in normal mode…"
                    : ""}
                </span>
              </div>
              {modeProblem ? (
                <ErrorState
                  className={s.modeError}
                  message={modeProblem.message}
                  hint={modeProblem.hint}
                  onRetry={() => void setMode(modeProblem.mode)}
                />
              ) : null}
            </Panel>

            {/* #1186: one list of what canvas-rgb found and what it can control. */}
            <FoundHardware />

            <Panel
              title="System report"
              className="help-report"
              actions={
                preview ? (
                  <span className="mute help-report-note">Tray app only</span>
                ) : (
                  <div className="help-report-head">
                    {failure ? null : (
                      <span className="fig help-count" aria-live="polite" aria-busy={report === null || undefined}>
                        {report ? `${receipt.length} characters` : <InlineSkeleton width="10ch" />}
                      </span>
                    )}
                    <Button
                      icon={clipboard.copied ? <Check size={16} /> : <Copy size={16} />}
                      onClick={() => void copy()}
                      disabled={!receipt}
                      size="sm"
                    >
                      {clipboard.copied ? "Copied" : "Copy"}
                    </Button>
                  </div>
                )
              }
            >
              {preview ? (
                <p className={s.info}>The system report is available in the tray app only.</p>
              ) : failure ? (
                <ErrorState
                  message="The report could not be read."
                  error={failure}
                  hint={readHint}
                  onRetry={() => {
                    setFailure(null);
                    load();
                  }}
                />
              ) : (
                <>
                  <Receipt text={receipt} label="System report" loading={report === null} />
                  <div className="help-report-actions">
                    <span className="mute help-report-note">
                      This is the exact text that goes to the clipboard.
                    </span>
                  </div>
                  {clipboard.refused && <ErrorState compact message="The report could not be copied: the clipboard refused it. Select the text above and copy it." />}
                </>
              )}
            </Panel>

            {/* One key in one place: the list before saving, the path and reveal after. */}
            <div id="diag-panel">
              <DiagnosticsPanel />
            </div>
            <Panel title="Report a problem">
              <ReportIssue report={report ?? trayReport} />
            </Panel>
            <RawLogsPanel />
            {/* #580: one fixed checklist, read on open and on Try again, never on the status
                poll. It sits on Help so Devices, Fans and Peripherals can all point at it. */}
            <DeviceChecklist />
          </div>

          <div className="help-side">
            {/* Here and not above the page: the notice arriving must not push the hero (#577). */}
            <SafeStartBanner onHelp />
            <SetupHelpRow />
            <Panel title="Go to">
              <div className="help-keys">
                <KeyRow
                  icon={Question}
                  label="User guides"
                  address="iamchumby.github.io/canvas-rgb/guides"
                  href={SITE_GUIDES}
                  external
                  onOpen={() => openAway(SITE_GUIDES)}
                />
                <KeyRow
                  icon={BookOpen}
                  label="Developer docs"
                  address="iamchumby.github.io/canvas-rgb/docs"
                  href={SITE_DOCS}
                  external
                  onOpen={() => openAway(SITE_DOCS)}
                />
                <KeyRow
                  icon={GithubLogo}
                  label="Source"
                  address="github.com/iAmChumby/canvas-rgb"
                  href={SOURCE}
                  external
                  onOpen={() => openAway(SOURCE)}
                />
                <KeyRow
                  icon={ShieldCheck}
                  label="Privacy"
                  address="…/docs/privacy.md"
                  href={PRIVACY}
                  external
                  onOpen={() => openAway(PRIVACY)}
                />
                <KeyRow
                  icon={Star}
                  label="Credits"
                  address="Projects and licenses"
                  href={CREDITS}
                />
              </div>
              {linkFailed && (
                <ErrorState compact message={LINK_FAILED} />
              )}
            </Panel>
            <Panel
              title="AI agents"
              actions={
                <Button
                  icon={agentClipboard.copied ? <Check size={16} /> : <Copy size={16} />}
                  onClick={() => {
                    void agentClipboard.copy(AGENT_PROMPT).then((ok) => {
                      if (!ok) setAgentPromptOpen(true);
                    });
                  }}
                  size="sm"
                >
                  {agentClipboard.copied ? "Copied" : "Copy prompt"}
                </Button>
              }
            >
              <p className={s.info}>
                Copy this into your AI agent. It says what the agent may do and what needs your yes.
              </p>
              <LicenceDisclosure
                label="Show the text"
                open={agentPromptOpen}
                onToggle={setAgentPromptOpen}
                className={s.agentDisclosure}
                caretClassName={s.agentCaret}
              >
                <div
                  className={s.agentPrompt}
                  tabIndex={0}
                  role="region"
                  aria-label="AI agent prompt, read only"
                  data-testid="agent-prompt"
                >
                  {AGENT_PROMPT}
                </div>
              </LicenceDisclosure>
              {agentClipboard.refused && (
                <ErrorState
                  compact
                  className={s.agentCopyError}
                  message="The prompt could not be copied: the clipboard refused it. Select the text above and copy it."
                />
              )}
            </Panel>
          </div>
        </div>
      </div>
    </div>
  );
}

/**
 * One key: an icon, its name, a short address and the arrow for a key that leaves the app. The
 * short address fits on one line; its `title` and the link's accessible name carry the full URL,
 * so a truncated address still says where the key goes. An internal key gets no external arrow.
 */
function KeyRow({
  icon: Glyph,
  label,
  address,
  href,
  external = false,
  onOpen,
}: {
  icon: Icon;
  label: string;
  address: string;
  href: string;
  external?: boolean;
  onOpen?: () => void;
}) {
  return (
    <ButtonLink
      href={href}
      variant="ghost"
      className="help-key"
      label={`${label}: ${external ? href : address}`}
      external={external}
      onClick={onOpen}
    >
      <Glyph size={18} className="help-key-icon" aria-hidden="true" />
      <span className="help-key-text">
        <span className="help-key-label">{label}</span>
        <span className="help-key-address fig" data-tip={href} data-tip-cut="">
          {/* A break opportunity after each slash, and none at a hyphen or inside a segment
              (the stylesheet's keep-all), so a short address wraps at a slash with its segments
              whole instead of filling the line and splitting canvas-rgb (#933 A-049). */}
          {address.split("/").map((part, i, parts) => (
            <Fragment key={i}>
              {part}
              {i < parts.length - 1 && <>/<wbr /></>}
            </Fragment>
          ))}
        </span>
      </span>
      {external && <ArrowSquareOut size={14} className="help-key-arrow" aria-hidden="true" />}
    </ButtonLink>
  );
}
