"use client";

// The first screen of a header's setup: what an ARGB header is, and the one honest way out for a
// header with nothing on it. Nothing on the hardware has changed yet; the session opens on Start.
//
// The first header of a visit gets the full introduction. The headers after it get a short card,
// because the owner has read the introduction already: "Next: JARGB 2. Is anything plugged into
// it?". When the header before was marked empty, the card says so above itself, with the way back.
//
// Marking the header empty is final and takes its lights out of every scene, so the key asks
// once, naming how many lights it affects, before it writes (ER4).

import { useState } from "react";

import { Button } from "@/components/Button";
import s from "@/views/chain/chain.module.css";

export function IntroStep({
  kind,
  zone,
  lightCount,
  previousEmpty,
  onEmpty,
}: {
  kind: "full" | "next";
  /** The header's name as the app shows it. */
  zone: string;
  /** The lights on this header now: what marking it empty gives up. */
  lightCount: number;
  /** The header before this one, if the owner marked it empty a moment ago. */
  previousEmpty: string | null;
  /** "Nothing is plugged in here": marks the header empty. */
  onEmpty: () => void;
}) {
  const [asking, setAsking] = useState(false);
  return (
    <div className={s.stepWrap}>
      {kind === "next" && previousEmpty !== null ? (
        <p className={s.notice} role="status">
          {previousEmpty} is marked empty. Set it up again from Devices, then add its lights to your scenes.
        </p>
      ) : null}
      {kind === "full" ? (
        <>
          <h3 className={s.prompt}>Tell the app about your lights.</h3>
          <p className={s.body}>
            Your motherboard has ARGB headers: small plugs for color-changing lights. Each fan or strip on
            one is a device. Your manual may call them connectors. This one is called {zone}. Look at your
            case and answer a few questions.
          </p>
        </>
      ) : (
        <>
          <h3 className={s.prompt}>Next: {zone}.</h3>
          <p className={s.body}>Is anything plugged into it?</p>
        </>
      )}
      <div className={s.emptyKey}>
        {asking ? (
          <>
            <p className={s.note}>
              Mark {zone} empty? The {lightCount} {lightCount === 1 ? "light on it leaves" : "lights on it leave"}{" "}
              every scene, and {lightCount === 1 ? "its name and split" : "their names and splits"} are lost. You can set the header up again.
            </p>
            <div className={s.aside}>
              <Button variant="ghost" onClick={() => setAsking(false)}>
                Keep it
              </Button>
              <Button variant="default" onClick={onEmpty}>
                Mark it empty
              </Button>
            </div>
          </>
        ) : (
          <>
            <Button
              variant="default"
              onClick={() => {
                if (lightCount === 0) onEmpty();
                else setAsking(true);
              }}
            >
              Nothing is plugged in here
            </Button>
            <p className={s.note}>Anything plugged in here stays dark and leaves your scenes.</p>
          </>
        )}
      </div>
      <p className={s.caption}>
        Later leaves every light as it is and hides setup until the window is opened again. Headers
        are not offered again by themselves; set one up from Devices when you want.
      </p>
    </div>
  );
}
