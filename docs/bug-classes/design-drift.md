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
  nothing defines, a named face in a stylesheet, a new hex or rgb()/hsl() literal outside
  `tokens.css`, and (#883) a raw type size, radius, duration or delay, a named color, or `oklch()`
  and the other color functions. The raw values that stay (loops, hairlines, text in a drawing's own
  units) are listed in the test with a reason each; circles (50%), pills (999px) and a step inside a
  token (`calc(var(--r-md) - 3px)`) pass as they are.
- [#882](https://github.com/iAmChumby/canvas-rgb/issues/882): DOM `title` tooltips are drawn by
  Windows. The app draws its own (`app/web/src/components/Tooltip.tsx` for icon keys, `data-tip` with
  `app/web/src/components/AppTooltip.tsx` for everything else), and `designTokenGuard.test.ts` fails
  on a DOM `title` attribute.
- **What neither sees:** a library's colors, radii, shadows and focus ring; shadows and spacing in
  our own code; an SVG drawing's `rx`/`ry`; a time handed to a JavaScript timer; one color literal
  swapped for another. When you add a third-party component, read its stylesheet and override each of
  these in tokens.
