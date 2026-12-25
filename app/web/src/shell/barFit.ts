// What the status strip's row needs, measured (#586). The strip and a user-named title share these,
// so "does it fit" has one answer. Widths are `offsetWidth`: an entrance animation's transform
// must not change the decision.

/** The shortest a user-named title may be drawn before it gives way (#586 R1). */
export const USER_TITLE_FLOOR = 12;

/** A name cut in the middle to `keep` characters. Code points, so an emoji is never split. */
export function middleCut(title: string, keep: number): string {
  const chars = Array.from(title);
  if (keep >= chars.length) return title;
  const left = Math.ceil(keep / 2);
  return `${chars.slice(0, left).join("")}…${chars.slice(chars.length - (keep - left)).join("")}`;
}

/** A measurer for text drawn in `el`'s font, or null where there is no canvas. */
export function textMeasurer(el: Element): ((text: string) => number) | null {
  const ctx = document.createElement("canvas").getContext("2d");
  if (!ctx) return null;
  const cs = getComputedStyle(el);
  ctx.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
  return (text) => ctx.measureText(text).width;
}

const px = (value: string) => parseFloat(value) || 0;

/** The row's items. The title's slot is `display: contents`, so its children stand in for it. */
export function rowItems(row: HTMLElement): HTMLElement[] {
  return ([...row.children] as HTMLElement[]).flatMap((el) =>
    el.classList.contains("strip-slot") ? ([...el.children] as HTMLElement[]) : [el],
  );
}

/** The width these children of `box` take side by side: widths, margins and the gaps between. */
export function widthOf(box: HTMLElement, items: HTMLElement[]): number {
  const drawn = items.filter((el) => el.offsetWidth > 0);
  const gap = px(getComputedStyle(box).columnGap);
  return drawn.reduce((sum, el) => {
    const cs = getComputedStyle(el);
    // The controls' left margin is `auto`: it is the row's spare room, not a need.
    const left = el.classList.contains("strip-controls") ? 0 : px(cs.marginLeft);
    return sum + el.offsetWidth + left + px(cs.marginRight);
  }, gap * Math.max(0, drawn.length - 1));
}

export type BarFit = {
  /** Where the page's one-line context is drawn. */
  context: "bar" | "body";
  /** Where the page's secondary keys are drawn. */
  secondary: "bar" | "menu";
  /** The fan profile switch: the segmented strip, or its dropdown when the names do not fit
   * at any window width (#933 A-050). Absent where the page has no profile switch. */
  profiles?: "segments" | "dropdown";
  rows: "1" | "2";
  /** Where the name of what is playing is drawn: beside the title, on the keys' line, or only its
   *  swatch (the page body then says the name). */
  now: "first" | "second" | "gone";
};

/**
 * One rule for everything that can leave the one-line row (#586 B9, B10, B12), in priority order:
 * the context leaves first, then the secondary keys go to the overflow, then the fan profile
 * switch becomes its dropdown (#933 A-050), and a name a person typed is cut. Each step is taken
 * only when the row does not fit without it, so a thing is in the bar whenever it fits there, and
 * nothing is ever drawn over its neighbour. A name that fits on no line leaves only its swatch.
 *
 * It must run with `data-measure` on the strip (nothing shrinks), and it leaves the attributes it
 * tried in place; the caller publishes the answer.
 */
export function fitBar(strip: HTMLElement, row: HTMLElement): BarFit {
  const root = document.documentElement;
  const answer: BarFit = { context: "bar", secondary: "bar", rows: "1", now: "first" };
  const apply = () => {
    root.dataset.barContext = answer.context;
    root.dataset.barSecondary = answer.secondary;
    root.dataset.barProfiles = answer.profiles ?? "segments";
    strip.dataset.barRows = answer.rows;
    strip.dataset.barNow = answer.now;
  };
  apply();
  const name = row.querySelector<HTMLElement>("[data-bar-user-title]");
  const measure = name ? textMeasurer(name) : null;
  const full = name?.getAttribute("aria-label") ?? "";
  const fits = (items: () => HTMLElement[], title = full) => {
    // The heading may be drawn cut right now: count the name the step asks about instead.
    const extra = name && measure ? Math.ceil(measure(title)) - name.offsetWidth : 0;
    return widthOf(row, items()) + extra <= row.clientWidth + 0.5;
  };
  const all = () => rowItems(row);
  const floor = middleCut(full, USER_TITLE_FLOOR);
  const now = row.querySelector<HTMLElement>(".strip-now");
  /** The last step of a one-line bar: the swatch stays and the page body says the name. */
  const oneLine = () => {
    if (now && !fits(all, floor)) {
      answer.now = "gone";
      apply();
    }
    return answer;
  };
  // The context leaves first (1), then the secondary keys (5), then the name is cut.
  if (!fits(all)) {
    answer.context = "body";
    apply();
  }
  if (!fits(all)) {
    answer.secondary = "menu";
    apply();
  }
  // The fan profile switch becomes its dropdown when the names still do not fit (#933 A-050):
  // the stylesheet's 900 px rule only knows the strip's width, not the names.
  if (row.querySelector(".rd-profile-segments") && !fits(all)) {
    answer.profiles = "dropdown";
    apply();
  }
  return oneLine();
}
