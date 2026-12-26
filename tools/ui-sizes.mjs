// The window sizes every check and every screenshot of the editor uses. One list, so a rule, a
// script and a review can never name different ones. docs/ui-rules.md says why each is here.
// 900x600 is the smallest window the app allows; 960x1032 is half a 1920 screen (Snap).
export const WINDOW_SIZES = [
  [1920, 1040],
  [1440, 900],
  [1280, 860],
  [1024, 768],
  [960, 1032],
  [900, 600],
];
export const SIZES_FLAG = WINDOW_SIZES.map(([w, h]) => `${w}x${h}`).join(",");
