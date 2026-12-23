"use client";

// The header setup flow: the screens that tell the app what is plugged into one ARGB header.
//
// The screen is a small flat instrument on the case: a printed bar, the labelled steps, the reason
// the flow exists in a recess, one stage of fixed height that holds whichever screen is on, and a
// foot whose slots (Later and the primary key) keep their places on every screen. A slot with no
// key stays empty, so the keys never move when the screen changes. Back sits in the bar's
// upper-left from the second question on (PW46). Everything it shows and every value it edits
// comes from `useChainSetup`; this file only draws it and decides what a key does.
//
// Leaving is the hook's business: Later ends the session, so the header goes back to the length
// it had, and then this screen closes. Close closes it after the commit has already ended the
// session.
//
// Once the owner has answered something, every way out asks first (#473): Later, Escape, a page
// change, the browser's Back and closing the window. A half-finished setup cannot be saved, so the
// question has two keys, stay and leave.

import type { ReactNode } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { CaretLeft, CaretRight, Check, CheckCircle } from "@phosphor-icons/react";

import { Button } from "@/components/Button";
import { LeavePrompt } from "@/components/LeavePrompt";
import { Mnemonic } from "@/components/Mnemonic";
import { cancelNavigation, continueNavigation } from "@/lib/navigationGuard";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import { useLeaveGuard, type LeaveReason } from "@/lib/useLeaveGuard";
import { closePending } from "@/lib/windowClose";
import { useFocusTrap } from "@/components/useFocusTrap";
import type { ChainView } from "@/proto/ChainView";
import { ConfirmStep } from "@/views/chain/ConfirmStep";
import { CountStep } from "@/views/chain/CountStep";
import { IntroStep } from "@/views/chain/IntroStep";
import { LengthStep } from "@/views/chain/LengthStep";
import { LitCountStep } from "@/views/chain/LitCountStep";
import { MirrorCheck } from "@/views/chain/MirrorCheck";
import { BlindStep, NothingLitPanel } from "@/views/chain/NothingLitPanel";
import { StartingStep } from "@/views/chain/StartingStep";
import { chainKey, markChainOffered } from "@/views/chain/offered";
import { useChainSetup, type ChainStep, type IntroKind } from "@/views/chain/useChainSetup";
import s from "@/views/chain/chain.module.css";
import { ErrorState } from "@/components/ErrorState";

/** The labels under the bar. A mirror skips the Count step, but the row keeps all three, so the
 * number of steps never shrinks under the owner and Check stays the third (PW45). */
const STEPS = ["Length", "Count", "Check"] as const;

/** What one step of the row is doing now. */
type StepState = "done" | "now" | "next" | "skipped";

/**
 * The state of every step for a screen. The Count step is marked skipped (not dropped) when the
 * devices mirror each other. Nothing is marked before the first question.
 */
function stepStates(step: ChainStep, mirror: boolean): StepState[] {
  const at =
    step === "intro" || step === "starting" || step === "error"
      ? -1
      : step === "count"
        ? 1
        : step === "check"
          ? 2
          : step === "done"
            ? STEPS.length
            : 0;
  return STEPS.map((_, i) => {
    if (mirror && i === 1) return "skipped";
    if (at < 0 || i > at) return "next";
    if (i === at) return "now";
    return "done";
  });
}

export interface ChainSetupProps {
  chain: ChainView;
  onClose: () => void;
  /**
   * The Later key's own way out, when it differs from the close path (#750): the takeover uses
   * it to put off both setup surfaces. Escape, Back and the close key keep `onClose`.
   */
  onLater?: () => void;
  /**
   * What the flow opens on. `full` is the introduction (the first header of a visit), `next` the
   * short card for a later header, `none` no introduction: the session opens at once (a flow opened
   * from a device's own row).
   */
  intro?: IntroKind;
  /** The header before this one, when the owner marked it empty a moment ago. */
  previousEmpty?: string | null;
  /**
   * True when the visit has more headers to show after this one. A header marked empty then closes
   * at once and the next one opens; otherwise the screen says it is marked empty.
   */
  more?: boolean;
}

export function ChainSetup({
  chain,
  onClose,
  onLater,
  intro = "full",
  previousEmpty = null,
  more = false,
}: ChainSetupProps) {
  const setup = useChainSetup(chain, intro);
  const root = useRef<HTMLDivElement>(null);
  // The foot's keys under Alt (#796, AK-25): L is Later, B is Back, and the one primary key on
  // screen carries its own letter (S Start and Save, N Next, T Try again, R Retry, C Close).
  // The letters underline only while Alt is held, and only this flow's keys answer while open.
  const alt = useAltHeld();
  // Leaving halfway (#473): an answer that is not saved yet is lost, so ask.
  const losing = setup.answered && setup.step !== "done";
  const [asking, setAsking] = useState<"later" | LeaveReason | null>(null);
  // The flow's own letters are dead behind the question.
  useAccessKeys(root, { enabled: asking === null });
  const prompt = useRef<HTMLDivElement>(null);
  const leavingNow = useRef(false);
  const { allowBack, dropSentinel } = useLeaveGuard({
    dirty: losing,
    sentinel: "canvasRgbChainSetup",
    onAsk: setAsking,
    isLeaving: () => leavingNow.current,
    strictEntry: true,
  });
  // A save that lands while the question is up leaves nothing to ask about.
  if (asking !== null && !losing) setAsking(null);
  useEffect(() => {
    if (losing || leavingNow.current) return;
    // A window close asked while the save was out goes on once it lands (#889).
    if (setup.step === "done" && closePending()) continueNavigation();
    else cancelNavigation();
  }, [losing, setup.step]);
  const stay = useCallback(() => {
    setAsking(null);
    cancelNavigation();
  }, []);
  useFocusTrap({ panelRef: prompt, onEscape: stay, capture: false, enabled: asking !== null });
  const escape = useCallback(() => (losing ? setAsking("close") : onClose()), [losing, onClose]);
  // The flow is the window's while it is open (#722): the keyboard goes in on open, Tab stays
  // inside, Escape leaves it, and closing it gives the keyboard back to the key that opened it.
  // Escape is the flow's own here, so the owners' listeners behind it never see it twice.
  useFocusTrap({
    panelRef: root,
    capture: false,
    onEscape: escape,
    initialFocus: () => root.current?.querySelector<HTMLElement>("[data-setup-primary] button") ?? null,
  });
  const [finishing, setFinishing] = useState(false);
  /** A ref as well as the state: two presses in one tick both read the state as it was rendered. */
  const finishingNow = useRef(false);
  const [marking, setMarking] = useState(false);
  const markingNow = useRef(false);
  const [retrying, setRetrying] = useState(false);
  const retryingNow = useRef(false);
  const zone = chain.zone_name;
  /** The lights the header has now: what a mark-empty gives up. */
  const lightCount = chain.parts.length;
  const states = stepStates(setup.step, setup.mirror);

  // A setup that is on screen is that header's one offer, wherever it was opened from: the
  // takeover, or a device's own row. Without the mark a header put off from its row would be
  // offered again by itself on the next visit to Scenes (#380).
  useEffect(() => {
    markChainOffered(chainKey(chain.device_id, chain.zone_index));
  }, [chain.device_id, chain.zone_index]);

  // A header marked empty while more headers wait: the next one opens at once.
  const emptied = setup.step === "done" && setup.doneKind === "empty";
  useEffect(() => {
    if (emptied && more) onClose();
  }, [emptied, more, onClose]);

  /** Save ends the flow; the key is held while the commit is out, so a second press cannot land. */
  const finish = async () => {
    if (finishingNow.current) return;
    finishingNow.current = true;
    setFinishing(true);
    try {
      await setup.confirm();
    } finally {
      finishingNow.current = false;
      setFinishing(false);
    }
  };

  /**
   * Retry sends again what failed: a commit, the empty call, or a whole new session. The key is
   * held while its call is out, and the hook drops a second one as well.
   */
  const retry = async () => {
    if (retryingNow.current) return;
    retryingNow.current = true;
    setRetrying(true);
    try {
      await setup.retry();
    } finally {
      retryingNow.current = false;
      setRetrying(false);
    }
  };

  /**
   * Mark empty writes the header's record once. The key is held while the call is out, and the hook
   * drops a second call as well: a second press cannot land.
   */
  const markEmpty = async () => {
    // A ref, not the state: two presses inside one tick both read the state as it was rendered,
    // and the second one's finish would let go of the key while the first call is still out.
    if (markingNow.current) return;
    markingNow.current = true;
    setMarking(true);
    try {
      await setup.markEmpty();
    } finally {
      markingNow.current = false;
      setMarking(false);
    }
  };

  /**
   * Later puts the header back and closes. The header was marked as offered when this screen came
   * up; the headers the visit has not shown yet are the takeover's to put off.
   */
  const putBack = () => {
    setup.later();
    (onLater ?? onClose)();
  };
  const later = () => (losing ? setAsking("later") : putBack());

  /** The owner chose to leave: the lights go back, then what they asked for happens. */
  const leave = () => {
    const why = asking;
    setAsking(null);
    leavingNow.current = true;
    allowBack();
    setup.later();
    dropSentinel(() => {
      // Escape closes as it always has; every other way out puts setup off, as Later does.
      (why === "close" ? onClose : (onLater ?? onClose))();
      if (why === "back") window.history.back();
      else if (why === "navigation") continueNavigation();
    });
  };

  /** Back keeps what was entered; the first question has no Back (Later is the way out). */
  const back = () => {
    setup.back();
  };

  const screen = (): ReactNode => {
    switch (setup.step) {
      case "intro":
        return (
          <IntroStep
            kind={intro === "next" ? "next" : "full"}
            zone={zone}
            lightCount={lightCount}
            previousEmpty={previousEmpty}
            onEmpty={setup.startEmpty}
          />
        );
      case "starting":
        return <StartingStep zone={zone} intent={setup.intent} />;
      case "lit":
        return (
          <LitCountStep
            copies={setup.copies}
            onCopies={setup.setCopies}
            onNothing={setup.noLight}
            onBlind={setup.cantSee}
          />
        );
      case "length":
        return (
          <LengthStep
            value={setup.length}
            max={chain.max_leds}
            capped={setup.capped}
            copies={setup.copies}
            onChange={setup.setLength}
          />
        );
      case "count":
        return (
          <CountStep
            zone={zone}
            length={setup.length}
            count={setup.count}
            parts={setup.parts}
            onCount={setup.setCount}
            onCountAgain={setup.countAgain}
          />
        );
      case "check":
        return setup.mirror ? (
          <MirrorCheck
            zone={zone}
            length={setup.length}
            copies={setup.copies}
            name={setup.mirrorName}
            onName={setup.setMirrorName}
          />
        ) : (
          <ConfirmStep
            parts={setup.parts}
            length={setup.length}
            max={chain.max_leds}
            onName={setup.setPartName}
            onKind={setup.setPartKind}
            onLeds={setup.setPartLeds}
          />
        );
      case "nothing":
        return (
          <NothingLitPanel
            zone={zone}
            lightCount={lightCount}
            busy={marking}
            onBlind={setup.cantSee}
            onEmpty={() => void markEmpty()}
          />
        );
      case "blind":
        return <BlindStep />;
      case "done":
        return (
          <div className={s.done}>
            <CheckCircle className={s.doneMark} size={28} weight="fill" aria-hidden="true" />
            <p className={s.doneText}>{setup.doneText}</p>
            {setup.doneNote ? <p className={s.second}>{setup.doneNote}</p> : null}
          </div>
        );
      case "error":
        return (
          <div className={s.errorScreen}>
            <ErrorState message={`${zone} did not answer.`} error={setup.error} />
          </div>
        );
    }
  };

  /** The foot: Later and the primary key on the right. Back lives in the bar above (PW46). */
  const foot = (): { later: ReactNode; primary: ReactNode } => {
    const laterKey = (
      <Button variant="ghost" data-access-key="l" aria-keyshortcuts="Alt+L" onClick={later}>
        {alt ? <Mnemonic text="Later" letter="l" /> : "Later"}
      </Button>
    );
    switch (setup.step) {
      case "intro":
        return {
          later: laterKey,
          primary: (
            <Button variant="primary" data-access-key="s" aria-keyshortcuts="Alt+S" onClick={setup.start}>
              {alt ? <Mnemonic text="Start" letter="s" /> : "Start"}
            </Button>
          ),
        };
      case "starting":
        return { later: laterKey, primary: null };
      case "lit":
      case "length":
      case "count":
        return {
          later: laterKey,
          primary: (
            <Button
              variant="primary"
              icon={<CaretRight size={16} aria-hidden="true" />}
              data-access-key="n"
              aria-keyshortcuts="Alt+N"
              onClick={setup.next}
            >
              {alt ? <Mnemonic text="Next" letter="n" /> : "Next"}
            </Button>
          ),
        };
      case "check":
        return {
          later: laterKey,
          primary: (
            <Button
              variant="primary"
              icon={<Check size={16} aria-hidden="true" />}
              busy={finishing}
              data-access-key="s"
              aria-keyshortcuts="Alt+S"
              onClick={() => void finish()}
            >
              {alt ? <Mnemonic text="Save" letter="s" /> : "Save"}
            </Button>
          ),
        };
      case "nothing":
      case "blind":
        return {
          later: laterKey,
          primary: (
            <Button variant="primary" data-access-key="t" aria-keyshortcuts="Alt+T" onClick={setup.tryAgain}>
              {alt ? <Mnemonic text="Try again" letter="t" /> : "Try again"}
            </Button>
          ),
        };
      case "done":
        return {
          later: null,
          primary: (
            <Button variant="primary" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onClose}>
              {alt ? <Mnemonic text="Close" letter="c" /> : "Close"}
            </Button>
          ),
        };
      case "error":
        return {
          later: laterKey,
          primary: (
            <Button
              variant="primary"
              busy={retrying}
              data-access-key="r"
              aria-keyshortcuts="Alt+R"
              onClick={() => void retry()}
            >
              {alt ? <Mnemonic text="Retry" letter="r" /> : "Retry"}
            </Button>
          ),
        };
    }
  };

  const keys = foot();
  /**
   * Back is offered from the second question on. On the first question of a row-launched flow it
   * would read as a cancel, and Later is the way out there (PW46).
   */
  const showBack = setup.step === "length" || setup.step === "count" || setup.step === "check";

  return (
    <>
      <div
        className={s.root}
        role="dialog"
        aria-modal={asking === null ? "true" : undefined}
        aria-label="Light setup"
        ref={root}
        tabIndex={-1}
      >
        <div className={s.frame}>
          <header className={s.bar}>
            <div className={s.barBack}>
              {showBack ? (
                <Button
                  variant="ghost"
                  size="sm"
                  icon={<CaretLeft size={16} aria-hidden="true" />}
                  data-access-key="b"
                  aria-keyshortcuts="Alt+B"
                  onClick={back}
                >
                  {alt ? <Mnemonic text="Back" letter="b" /> : "Back"}
                </Button>
              ) : null}
            </div>
            <div className={s.who}>
              <span className={s.kicker}>Light setup</span>
              <span className={s.zone}>
                {chain.device_name} · {zone}
              </span>
            </div>
          </header>
          <ol className={s.steps} aria-label="Steps">
            {STEPS.map((label, i) => {
              const state = states[i] ?? "next";
              const done = state === "done";
              const now = state === "now";
              const skipped = state === "skipped";
              return (
                <li
                  key={label}
                  className={s.stepLabel}
                  data-on={done || now ? "true" : "false"}
                  data-now={now ? "true" : "false"}
                  data-done={done ? "true" : "false"}
                  data-skip={skipped ? "true" : "false"}
                  aria-current={now ? "step" : undefined}
                >
                  {done ? (
                    <Check size={11} weight="bold" className={s.stepCheck} aria-hidden="true" />
                  ) : (
                    <span className={s.stepDot} aria-hidden="true" />
                  )}
                  {label}
                  {skipped ? <span className={s.stepSkipWord}>{" (skipped)"}</span> : null}
                </li>
              );
            })}
          </ol>
          <p className={s.why}>The app cannot see what is plugged into this ARGB header.</p>
          <div className={s.chainStage}>
            {setup.error !== null && setup.step !== "error" ? (
              <ErrorState
                className={s.error}
                message={setup.failureKind === "commit" ? "Couldn't save these devices." : undefined}
                error={setup.error}
                onRetry={setup.failureKind === "commit" ? undefined : () => void retry()}
                retryLabel="Retry"
                busy={retrying}
              />
            ) : null}
            {screen()}
          </div>
          <footer className={s.foot}>
            <div className={s.footLater}>{keys.later}</div>
            <div className={s.footPrimary} data-setup-primary>
              {keys.primary}
            </div>
          </footer>
        </div>
      </div>
      {asking !== null ? (
        <LeavePrompt
          promptRef={prompt}
          words={{
            name: "Leave the setup",
            title: setup.saving ? "Leave while saving?" : "Leave the light setup?",
            body: setup.saving
              ? `The save for ${zone} was sent and may still finish after you leave.`
              : // On the error screen the session is gone, so the lights are back already.
                `Your answers for ${zone} are not saved, and a half-finished setup cannot be saved. Leaving loses them${
                  setup.step === "error" ? "." : ", and the lights go back to how they were."
                }`,
            discard: { label: "Leave setup", letter: "l" },
            keep: { label: "Stay in setup", letter: "s" },
          }}
          onKeepEditing={stay}
          onDiscard={leave}
        />
      ) : null}
    </>
  );
}
