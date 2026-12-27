"use client";

import { STORY_STEPS } from "../../lib/front/story";

export function Story({
  storyRef,
  activeStep,
}: {
  storyRef: React.RefObject<HTMLElement | null>;
  activeStep: number;
}) {
  return (
    <section id="story" ref={storyRef} className="fp-story">
      <div className="fp-stage fp-pad">
        <ol>
          {STORY_STEPS.map((step, i) => (
            <li key={step.title} className={i === activeStep ? "on" : undefined}>
              {step.title}
            </li>
          ))}
        </ol>
        <div className="fp-cap" aria-hidden="true">
          {STORY_STEPS.map((step, i) => (
            <span key={step.caption} className={i === activeStep ? "on" : undefined}>
              {step.caption}
            </span>
          ))}
        </div>
      </div>
    </section>
  );
}
