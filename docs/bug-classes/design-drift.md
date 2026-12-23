# `cause:design-drift`: styling that reaches the screen without going through the design system

The design system is `app/web/src/styles/tokens.css` and the component layer. Anything else can
still draw: a library ships its own stylesheet, the browser has defaults for what nobody restyled,
a `var()` that names nothing is silently inherited, and a literal skips the other theme. jsdom
loads no stylesheet, so no unit test of a component sees any of this.

- [#373](https://github.com/iAmChumby/canvas-rgb/issues/373): a raw `<button>` had no font, so the
  Peripherals device keys were drawn in Arial (also in [css-layout.md](css-layout.md)).
- [#714](https://github.com/iAmChumby/canvas-rgb/issues/714): sonner's stylesheet put a system font
  stack on the toast lane; the code pane asked for `--mono` and `--sans`, which do not exist, so
  code was drawn in the proportional face; a tooltip inherited the mono, spaced capitals of the row
  it hung in; the report preview named `"JetBrains Mono"`, not the face the app loads.
- [#886](https://github.com/iAmChumby/canvas-rgb/issues/886): Next.js drew its own crash and 404
  screens, in a system face and its own colors. The app draws its own
  (`app/web/src/app/error.tsx`, `app/web/src/app/global-error.tsx`,
  `app/web/src/app/not-found.tsx`), and `tools/font-check.mjs` opens all three.
- **Class fix:** done for fonts (#714). `tools/font-check.mjs` (the `editor-layout` CI job) walks the
  views and overlays of the built editor in headless Chromium and fails when text, a field or a
  placeholder computes a face other than `--fu` or `--fm`, when code is not in `--fm`, or when a
  tooltip or the toast lane is not in `--fu`. A state it does not open is not covered: add a row for
  a new overlay. `app/web/src/test/designTokenGuard.test.ts` reads the source and fails on a `var()`
  nothing defines, a named face in a stylesheet, and a new color literal outside `tokens.css`.
- [#882](https://github.com/iAmChumby/canvas-rgb/issues/882): DOM `title` tooltips are drawn by
  Windows. The app draws its own (`app/web/src/components/Tooltip.tsx` for icon keys, `data-tip` with
  `app/web/src/components/AppTooltip.tsx` for everything else), and `designTokenGuard.test.ts` fails
  on a DOM `title` attribute. `DevicesView.tsx` keeps one until #715 rebuilds it (a named exception).
- **What neither sees:** a library's colors, radii, shadows and focus ring; named colors,
  `oklch()` and the other color functions, radii, shadows, spacing and durations in our own code;
  one color literal swapped for another. Sizes and the raw values are
  [#883](https://github.com/iAmChumby/canvas-rgb/issues/883). When you add a
  third-party component, read its stylesheet and override each of these in tokens.
