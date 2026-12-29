# UI rules for the editor

The rules a change to `app/web` is held to, and what checks each one. Code comments that name a bare
layout rule (`R1` to `R8`) mean the list at the end of this page. A comment with an issue number
beside it (`#580 R14`) means that issue's own list.

## Spacing

1. **Every gap, margin and padding is a step of the scale** in `app/web/src/styles/tokens.css`:

   | Token | px | Use |
   |---|---|---|
   | `--s05` | 2 | inside a tag or a tiny mark |
   | `--s1` | 4 | an icon and its word |
   | `--s15` | 6 | tight rows of small controls |
   | `--s2` | 8 | controls side by side |
   | `--s3` | 12 | a card's title and its content; a key's own sides |
   | `--s4` | 16 | between cards, and a card's padding |
   | `--s5` | 20 | between sections of a card |
   | `--s6` | 24 | between groups of cards |
   | `--s8` | 32 | the largest step |

   A 1px hairline and the offset that centers a handle on its point are geometry, not spacing.
   Checked by `app/web/src/test/designTokenGuard.test.ts`.
2. **One left edge per card.** The title, the text and the first control of every row start at the
   card's padding. Something may start further in only when what holds it is drawn (a box, a table
   row). Checked by `tools/ui-check.mjs`.
3. **No room for words that are not there.** At rest a card is as tall as what it shows. Checked by
   `tools/ui-check.mjs`.
4. **Nothing moves under the pointer.** What a person is pressing, dragging or typing in stays where
   it is while they do it. This is about the control in use, not the whole page: it is never a reason
   to break rule 3. A message that comes and goes does one of these instead:
   - it stands below everything the person may be using;
   - it shares a line that is already drawn;
   - it lies over the page.

   A key as wide as its longest label is fine: the box that holds the room is drawn.
   Checked by `tools/ui-check.mjs`.

## Type, corners and motion

- No text under 14px. Schibsted Grotesk for words, JetBrains Mono for figures.
- Corners: 6 to 10px on controls, 16px on cards.
- Every color, type size, corner and duration is a token, with a light and a dark set for colors.
- Motion takes 90 to 240ms. A figure counts to its new value and a meter slides to it inside that
  time. `prefers-reduced-motion` turns both off.
- Phosphor icons only. No glass and no glow on cards.

## Window sizes

1920x1040, 1440x900, 1280x860, 1024x768, 960x1032 (half a 1920 screen) and 900x600 (the smallest
window the app allows), in the dark and the light theme. `tools/ui-sizes.mjs` is the list; the checks
read it. There is no phone size: the editor is a desktop window. The website is checked at 1440 and 390.

## Checking a change

After a web build:

```powershell
node tools/ui-check.mjs --shots .build/shots
```

It opens every page at every size in both themes, using the Edge or Chrome that is installed,
measures the spacing rules and uses the controls that could make a page jump. It also reports text
or a control that is covered, cut off, past the window's edge, under 14px or too faint, and it opens
each page with very many things and with very long names. All of it takes 5 to 7 minutes; `--views fans`
narrows it, and `--mutate` proves that it still catches each fault. CI runs it.

`--shots` saves a picture of each page. **A review of a UI change opens the pictures of the pages it
touches**, at 1440x900 and 900x600 at least. A check finds a gap; only looking finds ugly.

## Layout

- **R1. A page never scrolls** at 960x700 or larger. A long list scrolls inside its own pane.
- **R2. The page's title is in the top strip**, with one line of context and the page's own actions.
- **R3. What is playing appears once per size:** in the rail when it is wide, in the strip otherwise.
- **R4. An action sits beside the thing it acts on**, and the save state beside Save.
- **R5. Layout follows the page's own width** (container queries), not the window's: wide from
  1500px, regular from 1000px, compact below.
- **R6. Columns before rows.** Different kinds of thing stand side by side where both fit.
- **R7. No empty column.** One that matters only while something is picked appears with the pick.
- **R8. An explanation is a tooltip**, not a line of text under a control.
