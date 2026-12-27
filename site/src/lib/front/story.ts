/**
 * Scroll story steps and progress math for the front page.
 */

import { clamp, type LightState } from "./light";

export type StoryStep = {
  title: string;
  caption: string;
  light: LightState;
};

export const STORY_STEPS: StoryStep[] = [
  {
    title: "Warm white on everything",
    caption: "White at 2700 K.",
    light: { m: "white", k: 2700, h: 0, fx: 0 },
  },
  {
    title: "Cool white behind the screen",
    caption: "Two groups: 2700 K on the desk, 6500 K behind the screen.",
    light: { m: "white", k: 2700, h: 0, fx: 0, two: true },
  },
  {
    title: "A slow purple fade",
    caption: "The Breathing effect.",
    light: { m: "fx", k: 2700, h: 0, fx: 4 },
  },
  {
    title: "Paint moving across every light",
    caption: "The Palette Knife effect, one picture across the whole setup.",
    light: { m: "fx", k: 2700, h: 0, fx: 1 },
  },
];

export const readStoryState = (
  rect: { top: number; bottom: number; height: number },
  viewportHeight: number,
): { step: number; inside: boolean } => {
  const span = Math.max(1, rect.height - viewportHeight);
  const progress = -rect.top / span;
  const inside = rect.top < viewportHeight * 0.35 && rect.bottom > viewportHeight * 0.75;
  const step = clamp(Math.floor(progress * STORY_STEPS.length), 0, STORY_STEPS.length - 1);
  return { step, inside };
};
