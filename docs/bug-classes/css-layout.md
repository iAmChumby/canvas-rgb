# `cause:css-layout`: a pane's scroll rule and the phone fallback key on different widths

On a desktop window `.content` is `overflow: hidden` (R1), so a column taller than the window needs its
own scrolling pane. On a phone (viewport 720 px and under) the document scrolled instead; that
fallback is gone with the phone layout (#934, below). The pane's
scroll rule was keyed on the page container (`@container page (min-width: 641px)`), but the phone
fallback is keyed on the viewport, and the icon rail (64 px) plus the content padding make the page
narrower than the window. Windows 721 to about 752 px wide had neither a pane scroll nor the document
scroll, so the content was clipped and unreachable.

- [#124](https://github.com/iAmChumby/canvas-rgb/issues/124): the What's new notes ran past the bottom
  of the window. The same gap existed for Settings (`.rd-settings-scroll`), Peripherals
  (`.peripheral-detail`) and Effects (`.rd-eff-inspector`), and for the Fans right panel.
- **Class fix:** done (#124). A pane scrolls by default and the `@media (max-width: 720px)` block in
  `app/web/src/styles/app.css` hands scrolling back to the document. One test,
  `app/web/src/styles/__tests__/updatesScroll.test.ts`, parses `app.css` and fails if any rule inside
  `@container page (min-width ...)` sets `overflow`. The layout itself is measured by a headless
  Chromium script at 390, 720, 721, 736, 752, 760, 900, 961 and 1440 px (`.build/updates-scroll.mjs`
  in the main checkout). Left: Displays, Devices and Fans may clip long real content with no pane of
  their own (UNKNOWN, not measured).
- **Phone fallback removed (#934):** the editor window's minimum size is 900x600, so the
  `@media (max-width: 720px)` document-scroll fallback (and every other sub-900 viewport rule) is
  unreachable code and is deleted. Panes keep their default scrolling; `minimumSize.test.ts` fails
  on any editor `@media` rule that targets a viewport below the minimum again. Container queries
  stay: a pane container is narrower than the window (788 px in a 900 px window) and can be small
  at any window size.

- A second mechanism, same cause: a control whose width comes from its content (a select that lays
  out every option, a row of `nowrap` words beside a key) meets a column whose width comes from the
  window, and at the sizes where the column is narrower the control draws past its panel's edge or
  wraps in the wrong place. jsdom has no layout, so no unit test sees it.
  [#263](https://github.com/iAmChumby/canvas-rgb/issues/263): the Attack Shark X6's LED mode select
  (`.select-trigger`, as wide as its longest option) passed the Lighting panel by 23 px at 1440 and
  15.7 px at 1024, because `.rd-peri-sections .prop-item` gave a control only the width its label
  left. [#268](https://github.com/iAmChumby/canvas-rgb/issues/268): in the Fans floor note,
  `.hot-controls` was `nowrap` but its figure's own `.row-wrap` was not, so at 1024, 960 and 390
  "°C" dropped 16.1 px under the figure, and at 960 and 390 "Reset to automatic" passed the note by
  17.7 and 23.9 px (measured on origin/main with the check below).
- [#271](https://github.com/iAmChumby/canvas-rgb/issues/271): a shown tooltip (`.tip-bubble`) was
  placed by CSS alone, so a long label ran past the window (Layout's "Place Channel 1" reached
  x = 1925 on a 1920 window) and was cut off by its pane (Peripherals' "Read again", 189.6 px past
  the pane's right edge at 1920, 199.2 px past the window's left edge at 390).
  `app/web/src/lib/tooltipPlacement.ts` is the collision rule in our own code (what Floating UI's
  `flip` and `shift` and Radix's collision padding do; no dependency): the bubble keeps the CSS's
  preferred side and alignment, slides along that edge to stay 8 px inside the window and inside
  the nearest ancestor that clips it, flips to the other side when the preferred one has no room,
  and wraps when the window has no room for one line. It is measured on show and again on resize
  or scroll while shown; the move has no transition, so reduced motion needs nothing extra.
  Six placement cases are unit-tested
  (`app/web/src/lib/__tests__/tooltipPlacement.test.ts`).
- **Class fix, second mechanism:** done (#263, #268, #285). `tools/overflow-check.mjs` serves the
  static export and measures the rows in its `VIEWS` list at the six redesign sizes in both
  themes, and nothing else. The rows: the first paint of every view (Layout, Effects, Devices,
  Displays, Peripherals, Fans, Settings, Updates), and these states: Peripherals once read, Fans
  with a limit set, Fans in Curve mode, Fans with the temperature source list open, the effect
  editor (Sample HTML's code), the StackBuilder (`?stack=Sunset glow`), Layout with a zone selected,
  with a part selected and with the Add part popover open, and Updates with a release waiting.
  Not measured: every other state, including the dialogs, toasts, the onboarding, every other
  popover and listbox, the StackBuilder's other layers and each other Effects state. It fails on:
  an element past the right edge of its `.panel`, its `.rule` note or its view's row container
  (Devices and the Effects gallery, which draw no panel); a note past its panel; any element past
  the window's right or left edge (`.content { overflow: hidden }` hides such an element, so a clip
  is no excuse); a `.panel` wider than the window or scrolling sideways; a document that scrolls
  sideways; a figure whose unit wraps under it; and a portal (a `Popover` or a `Select` list, both
  drawn into `body`) past the window on any side, or past the right edge of the box its opening
  control sits in. The control is found through `aria-controls` (a `Select`'s list, and a
  `Popover`'s panel: the `Popover` names itself on its anchor while open); a portal whose control
  is not found gets an `unknown` line in the row output and is counted in the summary, never
  passed, and only its window edges were measured. A view that measured nothing fails too. Fixed
  elements are measured against the window like any other. What it skips: anything not drawn
  (display none, visibility hidden, opacity 0), Layout's `canvas.stage-canvas` past the window's
  right edge while its own `.stage` clips it and sits inside the window, and content inside a
  scroller whose CSS says `overflow-x: auto|scroll` and whose own edge is inside the edge
  measured. An `overflow-y: auto` list or panel computes `overflow-x: auto` too, and is not such a
  scroller: what it holds past the panel edge is reported. `--mutate-overflow` plants fourteen
  overflows in every row, one per measuring path (a wider element in a box, an element outside any
  box past either window edge, a `.panel` past the window, a `.panel` wider than the window, a body
  wider than the window, an element past the panel inside a vertical scroller, a sideways-scrolling
  panel, a wrapped figure, a portal past its panel, a stage canvas past the left window edge, a
  stage canvas in a stage that does not clip, a sibling of a stage canvas past the window, a fit-window scroll pane that scrolls), fails
  when a row does not report the one planted, and prints per row which kinds it caught and which it
  did not. Since #271 `--hover-tips` replaces the edge measure with a hover pass over the rows
  that have no popup open: it hovers every control that draws a tooltip (the `Tooltip` wrapper and
  `data-tip`) and fails on a shown bubble that passes the window by more than 1 px or that an
  ancestor cuts off, and on a control something covers. A control under a layer named in the
  script's `COVERS` (an open sheet, popover or list) is listed and counted as not measured. Run it after
  `npm --prefix app/web run build`. Not in CI yet (it needs
  Playwright's browser). When it finds an overflow, let the row wrap as groups (the browser decides
  from the control's own width) and keep every state of a row the same width, so a state change
  never moves it.
- A third mechanism, same cause: a fit-window view grows a panel or a row after its layout was
  fitted, and a column ends up taller than the pane R1 gives it, so the pane scrolls at a desktop
  size and the last panel shows only its header.
  [#294](https://github.com/iAmChumby/canvas-rgb/issues/294): Settings gained the Audio source
  panel (#166) and the Warmth row (#50) after the fit, and at 1024x768 the left column ran 46 px
  past `.rd-settings-scroll` (673 px tall). The sideways measures above never see it, because
  nothing passes the window: the pane clips it. The fix reorders the panels so the browser's column
  balance puts Audio source with Rendering, and tightens the rows in a short window
  (`@container page (max-height: 720px)`: 1024x768 but not 1280x860, measured on the page container).
  [#299](https://github.com/iAmChumby/canvas-rgb/issues/299): the remaining twenty hits in that
  run: the Fans right panel scrolled 64 px at 1280x860 and 152 px at 1024x768, both themes and all
  four Fans rows, and the Effects inspector scrolled 42 px at 1024x768. The Fans fix is a short-window
  compaction (`@container page (max-height: 800px)` at 1280x860 and 1024x768, and
  `max-height: 720px` at 1024x768, wrapped in the desktop `@media (min-width: 721px)` as #294 is):
  the panel's inset, its head's gap, the field rows and the floor note tighten, the curve flattens
  through an `aspect` prop the editor passes at the same heights, and the stack's gap tightened to
  6 px. The Effects fix moves its short-window block to `max-height: 720px` (the 1024x768 case),
  wraps it in the same media query, and adds panel-head margin, zeroed property-row padding and
  tighter preset-line margins.
- **Class fix, third mechanism:** the check is in (#294); Settings was fixed there, and #299 fixes
  the Fans right panel and the Effects inspector the same way, by compacting for a short window
  rather than scrolling them. With both, the full overflow check reports 0 hits (276 view checks,
  0 hits, 0 unknown). `tools/overflow-check.mjs` reports, on a desktop size (721 px and over), each scroll pane in
  `FIT_PANES` (Settings, the Peripherals detail, the Effects inspector, the Fans right panel; What's
  new's notes scroll by design, #124, so they are left out) that scrolls or clips vertically
  (`scrollHeight` over `clientHeight` by more than 1 px), and each panel it cuts off at the bottom.
  A phone scrolls the document, so it is left out. `--mutate-overflow pane` plants a 40 px pane
  that holds a 120 px panel and fails when a row does not report it. Settings has rows for the
  states that make a panel taller (`settings-mic`, `settings-listen`, `settings-update`,
  `settings-dev`, `settings-failed`).
- **The third mechanism runs in CI** (#886, the `editor-layout` job, in shards). Until then it ran by
  hand and drifted to 200 hits. A pane that is honestly taller than a short window is declared in the
  script's `TALL` list, per view and size, with its reason: it must scroll, show a cut at its foot and
  take a Tab stop (`lib/scrollFocus.ts`), and the entry fails once the content fits. The Devices rows
  are left out until #715's list fits.
- A fourth mechanism, same cause: a box whose size comes from its content, and the content changes
  with the state. **The rule: a control keeps one size when its content changes.** A panel that is
  as wide as its content moves whenever that content changes, so the panel gets one width, and a
  figure that changes gets a fixed slot.
  [#367](https://github.com/iAmChumby/canvas-rgb/issues/367): the Scenes effect picker is a panel as
  wide as its content, and the line under its list says what the lights show, so pointing at a row
  moved the whole menu (313.45 px at rest to 373.52 px over "Screen Ambience", measured on
  origin/main in headless Chromium: the static export served on loopback, the menu opened and each
  row hovered in turn). Two things took the space: that line, whose words change with
  the pointer, and the PLAYING tag, which is drawn only on the row the group plays and moves to the
  row under the pointer while the preview runs - the row's third grid track was `auto`, so the tag
  took the room it needed.
  [#369](https://github.com/iAmChumby/canvas-rgb/issues/369): the color picker. The hex code had no
  width of its own, and the picker around it changed size while a color was dragged: the quick
  swatches are the other colors of the same effect, and the one that matched the color in the
  field was dropped, so the row of swatches lost an entry and the popover lost 34 px of height.
  The size was one cause; the report - "the color square looks like it shrinks and grows every
  time the hex code changes" - was the reveal from #187. The swatch's box never moved (32 px; the
  picker's preview 24 px, measured every frame of a two-second drag), but the mask animation ran
  again for every value of the stream: the preview was keyed by the color and replayed about
  every 180 ms. A reveal belongs to a change that lands once; a stream shows the color at once.
- **Class fix, fourth mechanism:** done (#367, #369). The picker's PLAYING tag sits in a fixed grid
  track (64 px) and the menu's width is set in the stylesheet
  (`app/web/src/views/scenes/scenes.module.css`), so every row and the menu itself are one size in
  every state. The hex code has a width of its own (7ch) with tabular digits, the swatch beside it
  never gives up its size (`flex: 0 0 auto`), and the quick swatches keep their count - the one
  that matches is marked, not dropped - so the picker keeps one size. One test over the editor's
  stylesheets (`app/web/src/styles/__tests__/layoutShift.test.ts`) checks the widths the boxes are
  given, and carries the class guard: no `:hover`, `:focus` or `:active` rule in any stylesheet of
  the editor changes the size of a box (hover-only content must not take space), and every panel
  whose content is live has one width. Siblings found by the search and fixed the same way: the
  status details panel (the frame rate, the frame time and the device count are live), the audio
  readings panel (the meter's cells, the figure in dB and the bands) and the fan bulk result panel
  (the duty each header runs at). Left, with the reason: every other panel is as wide as its
  content, which cannot change while the panel is open - the failed-files list, the fan profiles,
  the New effect menu, Play on, the scene and group menus, the effect and mask choosers (already
  `width: 320px`) and the "add to another group" menu. The layout itself is measured in headless
  Chromium: the static export is served on loopback, the menu opened, every row hovered in turn,
  and each box measured with `getBoundingClientRect()` before and after (the samples for #367 and
  #369 sit beside the screenshots in `.build/screens`, in the main checkout, which is gitignored).
- A fifth mechanism, same cause: a control's type comes from a different source than its
  neighbors' type, so two controls of the same kind are drawn in two different faces.
  [#373](https://github.com/iAmChumby/canvas-rgb/issues/373): the device keys on Peripherals were
  a raw `<button>` with no font of its own, so the browser's stylesheet gave them its default face
  (Arial 13.33 px) while the scene keys on Scenes, the same kind of control, were set in the app's
  own face at the body size.
- **Class fix, fourth mechanism:** the type of a tab is one shared class, `.tab-key`
  (`app/web/src/styles/app.css`), and no page sets a tab's font for itself: the scene key's own
  `font:` shorthand is gone (`app/web/src/views/scenes/scenes.module.css`), and the device key
  takes the shared class (`app/web/src/views/PeripheralsView.tsx`). One rule keeps every control
  in the app's face (`button { font-family: var(--fu) }`): a `<button>` does not inherit a font from
  the page, so a control that says nothing about its type is drawn in the system font. The sibling
  search found 29 such controls on the nine pages (the device key, the DPI chip, and the icon
  buttons, switches and swatches); after the fix a headless pass over every page finds 0 (the
  number fields stay in the app's mono face, which is the app's rule for figures).
- **The check, fourth mechanism** (`app/web/src/views/__tests__/PeripheralTabsType.test.tsx`):
  it renders both tab rows — the Peripherals device row and the Scenes strip — and asks *every*
  button in each for `.tab-key`, so a new raw `<button>` tab fails it (proved by adding one to
  each row, watching both cases fail, and taking it out again). The pinned "+" key in the Scenes
  strip is the one button that is not a tab, and it is named as the exception. The rule that
  `.tab-key` declares, and the `button` reset, are read from `app.css` instead of rendered:
  jsdom has no stylesheet. The "0 controls in the system face" number above is *not* this test's
  job — it comes from the headless scan over every page's controls, which is the check to re-run
  after a control is added.

- A sixth mechanism, same cause: a pinned header and the content it is pinned over share one
  scroll area, so a row can be drawn in the header's pixels and cut by its edge.
  [#469](https://github.com/iAmChumby/canvas-rgb/issues/469): the open group's picture band was
  `position: sticky` inside the sheet's own scrolling body, so its preset chips scrolled under it.
  Measured on origin/main in headless Chromium at the six editor sizes in both themes: a chip's box
  shared up to 2560 px2 with the flow across / each its own switch (1024x768), a 16 px strip on a
  desktop and 12 px on a phone of the scrolled content was drawn above the band's top edge, and a
  row of chips was cut by the band's edge ("Candy Cane" at 1024x768).
- **Class fix, sixth mechanism:** done (#469). The rule: a band that stays put is its own box, and
  the content under it scrolls in a pane of its own. A sticky element over the very scroller its
  content travels in is the mistake, because nothing then keeps the two boxes apart. The band is the
  sheet's header and the pane `.sheetScroll` is under it
  (`app/web/src/views/scenes/GroupSheet.tsx`), and the overlap, the strip above the band and the cut
  rows all measure 0 at every size in both themes. The check is
  `.build/screens/469/measure-469.mjs` (in the main checkout): it sweeps the sheet's scroll from top
  to bottom with a list long enough to pass the band, and fails on an overlap, a strip above the
  band or a clipped box.

- A seventh mechanism, same cause: a page box clips what grows past it, and a row's height is fixed while its words are not.
  [#596](https://github.com/iAmChumby/canvas-rgb/issues/596): Credits had no scrolling pane of its own, so on a desktop window everything below the first panel was cut off by `.content` and could not be reached.
  [#597](https://github.com/iAmChumby/canvas-rgb/issues/597): Devices in a wide, short window pinned its rows at 36 px after the wide layout had let a long name wrap, so the name drew over the row below (and an ARGB header's state words ran under the Set up key).
  [#591](https://github.com/iAmChumby/canvas-rgb/issues/591): below 720 px the page bar (Save, Apply, Revert) scrolled away with the page, so a change made far down Fans or Peripherals had no key left to send it.
- **Class fix, seventh mechanism:** done (#591, #596, #597). `tools/bar-check.mjs` (the `editor-layout` CI job, `.github/workflows/ci.yml`) walks every view and state it already measures, at the six editor sizes and 360x780, in both themes, and fails when
  (1) content that carries words or media reaches past the page box on an axis the page box clips, with no scroller between it and the page to bring it back (#596);
  (2) two sibling rows' boxes overlap, or a row whose content spills below its own box paints over the row under it (#597); or
  (3) at phone width the bar's primary action is outside the viewport with the page scrolled to its bottom (#591).
  Each failure names what it found: the element, the box and the pixels lost for a clip; both rows and the shared area for an overlap; and the phone check proves the page really scrolled before it judges the key.
  Proved against the bugs: with pre-#598 CSS, or the Credits pane made non-scrolling in a fixture that serves the real view a full notices asset, Credits reports thousands of px past the page box with no scroller to reach it; with the device rows pinned to 36 px, Devices reports `div.rd-dev-row paints 1030x21px over div.rd-light-row` at 1280x800; on origin/main's strip both Fans and Peripherals report "the primary action left the viewport when the page scrolled to its bottom" at 390x844 and 360x780 in both themes. On the fix the whole walk is 448 measurements with 0 failures.
  Left, and why: sideways overflow is the existing `docOverflow` check's job, not this one; a control's own words are laid out by the control (the overflow check owns them); tooltips and popovers are not counted as a row's ink; and only the states bar-check already drives are measured, not every dialog.

- An eighth mechanism, same cause: a shared control gains a block child (a caption), and one of its
  callers draws it in a one-line box of a fixed height.
  [#816](https://github.com/iAmChumby/canvas-rgb/issues/816): the scene rename in the page bar drew
  "Scene name" above the field, so the "Scenes" title moved up 16 px and the field's focus ring was
  clipped by `.rd-context`. The check missed it: its clip rule skipped everything inside
  `.rd-context` and compared widths only.
- **Class fix, eighth mechanism:** done (#816). `tools/bar-check.mjs` fails when a key, field,
  caption or heading in the bar (the focused field's ring included) passes the bar's row, the
  window or a clipping ancestor on any side; when a caption is stacked above its field in the bar;
  when the title leaves the keys' line on a one-row desktop bar; and when opening the scene rename
  moves the title.

- A ninth mechanism, same cause: a class or a fixed size is reused for two jobs, or a box that
  must keep its size is allowed to shrink. [#933](https://github.com/iAmChumby/canvas-rgb/issues/933):
  the chain header and its run strip shared one `.bar` class, so the header grew the strip's
  border and flex; the color chip set a 12 px size on an inline span, which ignores it; the
  group's 72 px preview strip shrank to 2 px inside the sheet's flex column; in an add-device
  row the group name took the room the device name needed; a tooltip whose control already held
  the focus when it bound was never placed; the LED 1 thumb sat on the LED it named, and dots
  lay under the pattern editor's stepper keys; the settings placeholder used two columns where
  the loaded page uses its own grid; and a scene key's bubble covered its rename field.
- **Class fix, ninth mechanism:** done (#933). The header keeps `.bar`, the run strip is
  `.runBar`; the chip is `display: block`; `.sheetRun` is `flex: none` in `.sheetScroll`;
  `.addName` grows while `.addWhere` and the row end truncate first; `Tooltip` places on bind
  when the control already holds the focus; the LED 1 thumb sits clear of its dot at
  (`Marker.grip`): inside the ring toward its center on a ring (stopping at the center on a ring
  too small for the clearance), and on a line or a grid on whichever side of its LED — above,
  below, beside or diagonal — keeps the hit circle on the surface and covers the least of the
  other LEDs, for every first LED and at every size; the pattern editor's stepper keys stay at
  the right end of the stage's top band for every arrangement (`.orderStepper`), above the dots,
  so the dots keep their size and no key meets the thumb; `SettingsShape` renders directly in the
  `.rd-settings-grid` columns with a `.settings-shape` rule that holds outside
  `.rd-settings`; and `SceneStrip` takes a `renaming` prop that holds its bubbles away.
  Guarded by `app/web/src/test/layout933.test.ts` (the CSS contracts), a `Tooltip` bind case,
  a `SettingsShape` shape case, a scene-strip renaming case, the LED 1 thumb case and a
  `dotLayout` case for the dots' size on the shallow surface. Measured in headless Chromium at 900x600 and 1440x900 in both themes,
  long and short names.
- **#933 continued (Fans, Displays, Help, first setup):** three more instances of a width or a
  place taken from the wrong box, plus two chart rules. The fan profile switch swapped to its
  dropdown only under a 900 px strip rule, so long profile names pushed Save past the window at
  1440 px; the strip fit (`shell/barFit.ts`) now measures the row and swaps to the dropdown —
  capped at 220 px — when the names still do not fit. The Displays two-column controls keyed off
  the page width (`@container page (min-width: 1000px)`) while each card is far narrower, so the
  Source trigger drew over the Unit field; each `.display-panel` is now its own named container
  (`display-card`) and the rule reads the card. The first-setup takeover zeroed `.content`'s
  padding for every page behind it, sliding the dimmed page into the corner; only the onboarding
  page gives up the padding now (`.content:has(.onboarding-page)`). The light-setup card itself
  took its stage height from a fixed 440px (`.chainStage`) instead of the window: at 900x600 the
  whole card (bar, steps, reason, stage, foot) stood 636px tall, centered, so `LIGHT SETUP` lost
  its top half above the window and the foot's Start key its bottom edge below it. `.root` now
  has a definite height (`height: 100%` of the takeover), `.frame` is capped at it
  (`max-height: 100%`), and the stage is the one part that shrinks (`flex: 1 1 440px;
  min-height: 0`; bar, steps, reason and foot are `flex: none`), scrolling inside its own box.
  The basis keeps it exactly 440px wherever the window has room, so at 1440x900 the card does
  not move by a pixel (every rect identical, step by step). At 900x600 the card is 552px tall
  with a 24px margin above and below at every step (intro, lit, length, count, check, done) in
  both themes, and the length step scrolls inside the stage (426px of content in a 356px stage).
  The Help addresses used
  `overflow-wrap: anywhere`, then `break-word`, and both let the line fill and split `canvas-rgb`
  mid-word; `word-break: keep-all` gives no break inside a segment and the markup offers a break
  after each slash only (`<wbr>`), so the address wraps at a slash with its segments whole. In
  the fan curve, the hot-limit figure was placed on an assumed-clear side of its line and
  overlapped the curve's end point; it now tries left, right, then a row lower, keeping the first
  spot whose box (point halos and line segments checked) hits neither. The chart height was a
  pure aspect of the column width with no floor (a 90 px plot at 1024x768, 67 px at 900x600); it
  keeps a 240 px minimum and the pane scrolls instead. Guarded by `layout933.test.ts` (the CSS and
  markup contracts), `FansHot.test.tsx` (figure side and minimum height) and `barFit.test.tsx`
  (the measured profile swap). Measured in headless Chromium at 900x600, 1024x768 and 1440x900 in
  both themes, with eleven fan profiles including a 57-character name.
- **#933 continued (stack builder, new effect):** more instances of a place taken from the wrong
  box. The drop pill's inside-top fallback forgot the Whole canvas strip's height and sat under
  it; the layers panel's rows keyed their short label off the viewport width, so at the rail
  widths the meta line truncated beside keys that never wrapped; the speed pill sat on the
  frame's foot, where the part-name chips are drawn; the short-window column kept the library
  tray ahead of the layers being built; the new-effect copy list stopped at a fixed 240px inside
  a column with room to spare; and its thumbnail kept its own 96px size inside a 64px clipped
  box, cutting its waiting words in half. Fixes: the fallback clears `STRIP_PX`; `.rd-layers`
  is a named container and `@container rd-layers (max-width: 600px)` wraps the row keys under
  the text with the short label; the pill rises only while `.rd-parts` is drawn
  (`.rd-canvas:has(> .rd-parts)`); the short-window block orders the library panel after the
  layers; `.eff-choose` and its first panel flex so `.eff-choose-list` grows and scrolls only
  when the window is too short; and `.eff-choose-thumb .thumb-sm` takes the box's 64x40, where
  the waiting words give way to the mark. Guarded by six contracts in
  `app/web/src/test/layout933.test.ts`. Measured in headless Chromium at 900x600, 1024x768,
  1280x860, 1440x900 and 1920x1040 in both themes.

- Website frame (#957): `.site-section` lacked `scroll-margin-top: var(--header-h)` so sticky
  header jumps hid section headings; `.site-code pre` wrapped the 64-character SHA-256 hash;
  `breakable()` / `breakAfterSeparators()` broke after capitals and hyphens and emitted `<wbr>`
  inside `.token-nowrap` (which Chromium still breaks on); and the phone route tree was an
  unbounded script-only block. Fixed with `scroll-margin-top: var(--header-h)`, a scrolling
  `.site-code-hash`, fixed break rules with no `<wbr>`
  inside flag groups and a no-break span around every hyphenated word (the browser breaks after a
  hyphen by itself), and a bounded native
  `<details>` disclosure; guarded by `site/tests/site-frame.test.mjs`.

- A tenth mechanism, same cause: a minimum height inside a box that clips (`overflow: hidden`), where
  the box can be given less room than the minimum. The minimum then wins over the room, and what
  sits below it is cut off where it stands, with no scroller of its own to reach it.
  [#1206](https://github.com/iAmChumby/canvas-rgb/issues/1206): at 900x600 with the ARGB banner
  showing, the stacked effect-editor code pane gets 181px; `.eff-code-body` kept
  `min-height: 180px` under a 38px head, so in the installed app the last line of code and the foot
  of its scrollbar were clipped by the pane's edge (measured in the demo export: the body ended
  12.6px below the pane and the head was squeezed from 38px to 14px, its row invisible).
  **Class fix:** done (#1206). The body's floor is five code lines
  (`min-height: calc(var(--code-line) * 5)`), the head is `flex: none`, the host's whole-line
  rounding keeps one line instead of rounding to nothing, and the loading skeleton takes the
  pane's height instead of its own 180px. The errors list under the code shares the pane by
  floors that fit it together (#1206 review): while errors show, the body's floor drops to three
  lines and the list keeps 61px — one whole error row wrapped onto two lines — and past that
  floor the list shrinks and scrolls inside its own cap, so the first error stands whole, at
  least three whole lines of code stand beside it, and later errors are reached by scrolling the
  list. (At first the list simply shrank to whatever the body's five lines left, 13-26px at
  900x600, and cut the first error in half.) The body grows from zero (`flex: 1 1 0`), so the list
  takes its room first: growing from the code's own height, the body kept room it did not need and
  the second error was hidden at 1440x900. Each floor carries one spare pixel, because a floor of
  exactly three lines can lay out a hair under three and the whole-line rounding then shows two.
  Measured at 900x600 with and without the banner and
  with the leave prompt open, in both themes, and with errors showing: the last line reachable,
  the scrollbar whole, no half line, the document not scrolling. Guarded by
  `tools/overflow-check.mjs` §6 (the `effects-editor-banner` row: the cursor is taken to the last
  line and the body, host, scroller, head and that line are measured against the pane's own
  bottom edge, with the old 180px floor it reports the clip; the `effects-editor-errors` row adds
  the errors state — with the pre-review floors it reports the first error ending 38px below the
  inside of its list at 900x600, and it reports errors hidden while the code has room to give).
  Searched for siblings: the stack builder's picked-layer panel keeps its 180px
  floor inside the side column's `overflow: hidden` (`app/web/src/styles/app.css`), measured never
  binding (247px of room at 900x600, the presets panel whole below it); the onboarding panel's
  520px floor sits under the 552px the frame allows at the smallest window (#933); the unknown
  devices textarea's 204px stands inside a scrolling list; the receipt's 320px is held by a pane
  that scrolls itself. Left UNKNOWN, not measured: the pattern stage's 120px floor
  (`app/web/src/views/patterns/patterns.module.css`), whose editor does not open on the demo
  patterns route in a probe.
- **Room held for words that are not there:** "nothing may move" was met by laying out the longest
  message unseen (`visibility: hidden`, a fixed height, a transparent edge), so cards at rest showed
  gaps and indents with no cause a person could see: the update state line (two lines and a 15px
  indent for one short sentence), the Fans bulk bar (86px, 126px at 900x600, for a hint), the line
  under the fan status, the preset note, the peripherals frame. **Rule:** hold room only inside a box
  that is drawn anyway (a key as wide as its longest label). A message that comes and goes stands
  below everything the person may be pressing, shares a line that is already there, or lies over
  the page. Measured at 1440x900 and 900x600: ticking a header, writing a curve point, a refused
  write and changing a preset's value move no control.
  **Class fix:** done. `docs/ui-rules.md` holds the rules, `tools/ui-check.mjs` folds away everything
  unseen on every page and fails if anything visible moves, and `designTokenGuard.test.ts` refuses a
  gap typed by hand (about 250 were).
