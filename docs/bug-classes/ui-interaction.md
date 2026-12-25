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

- [#930](https://github.com/iAmChumby/canvas-rgb/issues/930): keyboard focus was dropped by
  the controls themselves. A pending control was disabled, dropping focus to the page top; a
  radio group could have no tab stop at all; a blocked checkbox drew the partly-ticked minus
  while `aria-checked` said unticked.
- **Class fix:** done (#930, #932). Pending never disables: `Chip` refuses presses through
  `aria-disabled` and a guarded click (its keys still reach their handlers, so the scene
  strip's Ctrl+Arrow reorder works while a switch is in flight), as `Button` already does for
  busy; the pressed look also excludes `aria-disabled`. A radio group always has one tab stop
  (checked-and-enabled, else first enabled, else none) and its arrows start from the focused
  choice. The tick glyph is one shared component (`TickGlyph` in `Checkbox.tsx`, used by the
  phone fan card too) and matches `aria-checked`. A per-second countdown is not a live region,
  a drag readout announces only the settled value, and an expand key names its panel with
  `aria-controls` (#930, #932). Siblings checked: `InspectorSection` and `Select` already
  carry `aria-controls`, and `ColorField`'s anchor gets one from `Popover` while open; the
  other `aria-live` spans announce discrete status changes, not per-tick counters or
  per-drag floods.
- [#931](https://github.com/iAmChumby/canvas-rgb/issues/931): a drag surface that captured every
  pointer let a second finger fight the first over the value, and a drag the browser interrupted
  (pointercancel or lost capture) stranded the live-changed value uncommitted. The class rule,
  already on the AngleDial, the Slider and the rail handle, now covers the HueRing and the color
  picker's square and strip: one owner pointer per surface, freed by up, cancel or lost capture,
  and the HueRing saves the last shown angle when its drag is interrupted. The disabled HueRing
  also leaves the tab order, as the dial and slider already did. Covered by
  `app/web/src/components/__tests__/TypedValues931.test.tsx`, driving real pointer events
  (down, move, a second pointer, cancel) through the controls.
- [#931](https://github.com/iAmChumby/canvas-rgb/issues/931): an Escape that cancels a lifted
  strip drag cleared the press but not the flag that swallows the release's click, and the
  flag-clearing key listener was registered after the Escape handler, so it cleared the mark
  in the same key dispatch. The class rule now covers both reorder strips (scenes and pattern
  frames): Escape ends a lifted drag by marking the following click canceled, the clear runs
  first, and the next press clears the mark again. The group and member grips were checked:
  neither has a click handler, so their canceled releases do nothing; the stack builder's
  drag session already swallows a canceled release as a click.
- [#931](https://github.com/iAmChumby/canvas-rgb/issues/931): a keyboard resize that passed the
  arrow's own sign to the resize helper moved the near edge outward for Left and Up, so every
  Shift+Arrow grew the rectangle. The desk keys now resize from the far (right and bottom)
  edges: Right and Down grow them, Left and Up shrink the same edges, inside the desk and down
  to the smallest area.
- [#931](https://github.com/iAmChumby/canvas-rgb/issues/931): a preview-only state was restored
  only on unmount, and re-picking the playing effect rewrote its props from the effect
  detail's starting values. Both put a look or a no-op in as a saved choice. The effect picker
  now restores the group's own effect on `pagehide` and on the page becoming hidden (the
  shell's close answer dispatches `pagehide` for its last calls, and hiding to the tray is
  that same path) unless the owner chose, and picking the effect already playing keeps its
  tuned props with no undo step.
