/**
 * RGB white-balance tuning defaults and labels for the front page.
 */

export const TUNING_MIN = 40;
export const TUNING_MAX = 100;
export const TUNING_STEP = 0.5;

export const TUNING_CHANNELS: Array<{
  index: 0 | 1 | 2;
  label: string;
  id: string;
  hue: string;
}> = [
  { index: 0, label: "Red", id: "g0", hue: "#ff6a5c" },
  { index: 1, label: "Green", id: "g1", hue: "#5fe08e" },
  { index: 2, label: "Blue", id: "g2", hue: "#6f93ff" },
];
