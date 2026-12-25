# `cause:ui-interaction`: hit-testing that skips elements

The editor asks "what is under the pointer?" with `document.elementsFromPoint`. That call skips
elements with `pointer-events: none`, so a press on such an element lands on whatever sits behind it.

- [#3](https://github.com/iAmChumby/canvas-rgb/issues/3): grabbing a part inside the case drags the
  whole case. Offline zones had `pointer-events: none` in the pre-#3 editor's desk stylesheet (since
  removed), so the case's `partUnder()` guard in its `PreviewStage.tsx` found no part and started a
  case move.
- **Class fix:** done (#3). The layout stage no longer asks the DOM what is under the pointer: one
  geometric hit-test, `app/web/src/lib/hitTest.ts`, picks the target from live geometry (rotation
  included) by a fixed rule, with unit tests. Siblings: the fan curve points now need 4 px of travel
  before they move (a click no longer nudges them); no other `elementsFromPoint` or
  `pointer-events: none` remains on a draggable. Left: overlapping curve points 1 °C apart pick the
  first in sorted order, not the nearest; arrow-key nudging moves a selected case alone and ignores
  locks (unchanged from before #3; pointer drags carry and respect locks).

- [#105](https://github.com/iAmChumby/canvas-rgb/issues/105): dragging a slider cap showed the
  browser's no-drop cursor instead of moving the value. A press on the slider never canceled its
  default (`app/web/src/components/Slider.tsx`), so Chromium started a text-selection drag from the
  compatibility mousedown (headless-Chromium evidence: on the old Slider every press-drag fired
  `selectstart` once, `dragstart` 0; the HueRing did the same, so the sibling was real). The same
  fault shape was in the hue ring, the color picker's saturation/brightness square and hue strip,
  and the stack area picker's desk; the fan curve points, the layout stage's part press, its
  handle drags and its middle-button pan already canceled their defaults, but the stage's
  empty-desk marquee did not.
- **Class fix:** done (#105). One helper, `app/web/src/lib/pressDrag.ts`, is the whole rule:
  `cancelPress` cancels the press (and, for a keyboard-operable control, focuses the surface with
  `focusVisible: false`, so the keyboard keeps working after a mouse press without claiming the
  keyboard's ring), and `refuseDragStart` refuses any dragstart the browser still tries from
  inside. Canceling the press also canceled the mousedown that moved focus, so `cancelPress`
  moves focus itself: what is focused outside the pressed surface is blurred (a field's draft
  commits on blur), what is inside keeps focus. Every pointer-drag control goes through it — the
  Slider, the HueRing, the color picker's square and strip, the stack area picker's desk, the
  fan curve points and the layout stage's pan, handle, part-press and marquee branches — and
  each surface also carries `user-select: none` and `-webkit-user-select: none` in its own CSS,
  with `draggable={false}` on the HTML controls (Slider, HueRing, ColorPicker); the SVG and stage surfaces rely on the canceled press. One test over every surface
  (`app/web/src/components/__tests__/PressDrag.test.tsx`): a pointerdown is defaultPrevented, a
  dragstart is refused, the surface says it is not draggable, and a focused field outside still
  blurs. A disabled control keeps the old press on purpose: a click on it must still blur — and
  so commit — a field focused elsewhere. Left: the per-control fault on real hardware rests on
  the same headless `selectstart` evidence as #105 (UNKNOWN per control until one real
  press-drag); the stage's own `user-select: none` stays as the second guard for the empty-desk
  marquee.

- [#931](https://github.com/iAmChumby/canvas-rgb/issues/931) and
  [#930](https://github.com/iAmChumby/canvas-rgb/issues/930): typed drafts and keyboard focus
  were dropped by the controls themselves. An arrow step read the prop instead of the typed
  draft, a short hex code was discarded as if blank, a second pointer could steal a drag, and
  a pending control was disabled, dropping keyboard focus to the page top.
- **Class fix:** done (#931, #930). A typed value steps from the draft (`FigureField` clears
  the draft as it applies the step; `NumberField` keeps its step-from-prop rule with tests).
  A short or wrong hex code stays in the field, marked invalid, with the existing instruction
  text (#931). Every drag surface has one owner pointer; a lost capture commits the last
  dragged value (#931). Pending never disables: `Chip` refuses presses through `aria-disabled`
  and guarded handlers, as `Button` already does for busy. A radio group always has one tab
  stop (checked-and-enabled, else first enabled, else none), a blocked checkbox's glyph matches
  `aria-checked`, a per-second countdown is not a live region, a drag readout announces only
  the settled value, and an expand key names its panel with `aria-controls` (#930, #932).
  Siblings checked and left: the other `aria-live` spans announce discrete status changes, not
  per-tick counters or per-drag floods, and `Button`'s busy split already had the pending
  shape. Left: #932's other `aria-expanded` keys (`ColorField`, `InspectorSection`, `Select`)
  still name no panel; they were outside the named items.
