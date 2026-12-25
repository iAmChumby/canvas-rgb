"use client";

// The builder's library (#257 phase 2): what you can place. A rail at 1180 px and wider, a tray
// under the stage at 721-1179, and a tab on a phone. Two tabs — Effects and Masks — a search, and
// two columns of Thumb tiles; the masks list leads with the six that read best as masks. The last
// tile opens the code flow. A tile adds on a click or a tap, and lifts on a drag or Space/Enter.

import { useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent, type Ref } from "react";
import { Code, DotsNine, MagnifyingGlass } from "@phosphor-icons/react";
import { Segmented } from "@/components/Segmented";
import { Thumb } from "@/components/Thumb";
import { Highlighted, matchEffect } from "@/components/Search";
import {
  addLayerRefusal,
  isHtmlEffect,
  knownEffectIds,
  maskRefusal,
  MASK_LEAD_EFFECTS,
} from "@/views/effects/stackDraft";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { StackLayer } from "@/proto/StackLayer";
import { ErrorState } from "@/components/ErrorState";
import { Button } from "@/components/Button";
import { SkeletonLines } from "@/components/Skeleton";
import { useRovingList } from "@/lib/useRovingList";
import { useSnap, retryEffects } from "@/lib/store";
import { PatternTile } from "@/views/effects/PatternTile";
import s from "@/views/effects/Library.module.css";

export type LibraryMode = "rail" | "tray" | "tab";
type LibraryTab = "effects" | "masks";

const dragHint = (name: string, mask: boolean) =>
  mask ? `Add ${name}; drag it onto a layer to use it as that layer's mask` : `Add ${name}; drag it onto the stage to place it`;

export function Library({
  mode,
  effects,
  layers,
  problem,
  containerRef,
  onAdd,
  onLiftStart,
  onLiftKey,
  onWriteCode,
}: {
  mode: LibraryMode;
  effects: EffectSummary[] | null;
  /** The stack's layers: the cap a tile would refuse with is read from them. */
  layers: StackLayer[];
  /** The last refusal, said under the grid beside the tiles it belongs to. */
  problem: string | null;
  containerRef?: Ref<HTMLDivElement>;
  onAdd: (effect: string) => void;
  onLiftStart: (effect: EffectSummary, event: ReactPointerEvent<HTMLButtonElement>, asMask: boolean) => void;
  onLiftKey: (effect: EffectSummary, event: ReactKeyboardEvent<HTMLButtonElement>, asMask: boolean) => void;
  onWriteCode: () => void;
}) {
  const [tab, setTab] = useState<LibraryTab>("effects");
  const [query, setQuery] = useState("");
  /** The saved patterns, so a pattern tile draws its own dots in their colours (#936 A-010). */
  const patterns = useSnap((st) => st.patterns);
  /** The read's error, so an unread list waits or fails instead of posing as empty (#920 A-103). */
  const effectsError = useSnap((st) => st.effectsError);
  const knownIds = useMemo(() => knownEffectIds(effects), [effects]);

  const tileDisabled = (effectId: string): boolean => {
    if (addLayerRefusal(layers, effectId, knownIds) === null) return false;
    // At the layer (or HTML) cap, a mask tile stays draggable when it can mask an existing layer.
    if (tab !== "masks") return true;
    return !layers.some((layer) => maskRefusal(layers, layer.id, effectId, knownIds) === null);
  };

  const rows = useMemo(() => {
    const all = (effects ?? []).filter((effect) => !effect.id.startsWith("stack:"));
    const ordered =
      tab === "masks"
        ? [
            ...MASK_LEAD_EFFECTS.flatMap((id) => all.filter((effect) => effect.id === id)),
            ...all.filter((effect) => !(MASK_LEAD_EFFECTS as readonly string[]).includes(effect.id)),
          ]
        : all;
    const q = query.trim();
    return ordered
      .map((effect) => ({ effect, match: matchEffect(q, effect.name, effect.description) }))
      .filter((row): row is { effect: EffectSummary; match: NonNullable<typeof row.match> } => row.match !== null)
      .sort((a, b) => (b.match.score ?? 0) - (a.match.score ?? 0));
  }, [effects, query, tab]);

  /**
   * The tiles are one Tab stop (#723): Tab enters the grid once, the arrows cross it, and
   * crossing adds nothing. A tile that refuses (the stack is full) is disabled and holds no
   * stop: the arrows pass over it. Space and Enter keep their lift, on the tile itself. The
   * count is the tiles as rendered and enabled — the search-filtered rows that do not refuse,
   * plus the code tile — so the stop can never sit past the last tile Tab can reach.
   */
  const gridRef = useRef<HTMLDivElement | null>(null);
  const roving = useRovingList({
    container: gridRef,
    count: rows.filter(({ effect }) => !tileDisabled(effect.id)).length + 1,
    axis: "grid",
    item: "[data-roving-item]:not([disabled])",
  });

  return (
    <div className="rd-library" data-mode={mode} ref={containerRef}>
      <div className="rd-library-head">
        <Segmented<LibraryTab>
          label="What the library shows"
          value={tab}
          options={[
            { value: "effects", label: "Effects" },
            { value: "masks", label: "Masks" },
          ]}
          onChange={setTab}
        />
      </div>
      {/* The same search shape as the Effects page (#746): a leading magnifier says the
          typing filters at once, and the prompt names what it searches. */}
      {/* The search's name stays on screen while a query is typed, as the Effects page's does
          (#746): a caption above the field, never only the placeholder. */}
      <span className={s.searchField}>
        <span className={s.searchLabel} aria-hidden="true">
          {tab === "masks" ? "Search masks" : "Search effects"}
        </span>
        <span className="effect-search" style={{ width: "100%" }}>
          <MagnifyingGlass className="effect-search-icon" size={14} aria-hidden="true" />
          <input
            className="text-in rd-library-search"
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={tab === "masks" ? "Search masks" : "Search effects"}
            aria-label={tab === "masks" ? "Search masks" : "Search effects"}
          />
        </span>
      </span>
      {tab === "masks" && (
        <p className="rd-library-note">The six that read best as a mask come first.</p>
      )}
      <div className="rd-library-scroll">
        <div className="rd-library-grid" ref={gridRef} onKeyDown={roving.onKeyDown}>
          {rows.map(({ effect, match }) => {
            const refusal = addLayerRefusal(layers, effect.id, knownIds);
            const disabled = tileDisabled(effect.id);
            const maskOnly = refusal !== null && !disabled;
            const tip = disabled
              ? undefined
              : maskOnly
                ? `Drag ${effect.name} onto a layer to use it as that layer's mask`
                : dragHint(effect.name, tab === "masks");
            const description = disabled
              ? (refusal ?? undefined)
              : maskOnly
                ? `${refusal}. Drag it onto a layer to use it as that layer's mask.`
                : dragHint(effect.name, tab === "masks");
            return (
              <button
                key={effect.id}
                type="button"
                className="rd-library-tile"
                data-roving-item=""
                tabIndex={disabled ? -1 : undefined}
                data-lib-tile="true"
                data-effect={effect.id}
                aria-label={`Add ${effect.name}`}
                data-tip={tip}
                aria-description={description}
                disabled={disabled}
                onPointerDown={(event) => onLiftStart(effect, event, tab === "masks")}
                onKeyDown={(event) => onLiftKey(effect, event, tab === "masks")}
                onClick={() => onAdd(effect.id)}
              >
                {/* A pattern has no canvas picture: the tile draws its dots in their colours,
                    or the mark of a picture made of LEDs while the library loads (#936 A-010). */}
                {effect.kind === "pattern" ? (
                  (() => {
                    const doc = patterns?.find((p) => p.id === effect.id);
                    return doc ? <PatternTile pattern={doc} size="sm" /> : <DotsNine size={18} />;
                  })()
                ) : (
                  <Thumb id={effect.id} size="sm" label={effect.name} />
                )}
                <span className="rd-library-name">
                  <Highlighted text={effect.name} ranges={match.ranges} />
                </span>
                {refusal ? (
                  <span className="rd-library-why">{refusal}</span>
                ) : (
                  isHtmlEffect(effect.id) && <span className="rd-library-tag">HTML</span>
                )}
              </button>
            );
          })}
          {effects === null && effectsError !== null ? (
            <div className="rd-library-state">
              <p className="dim">The effect list could not be read</p>
              <Button size="sm" onClick={() => void retryEffects()}>
                Try again
              </Button>
            </div>
          ) : effects === null ? (
            <div aria-busy="true">
              <SkeletonLines rows={3} />
              <span className="sr-only" role="status">
                Loading effects
              </span>
            </div>
          ) : (
            rows.length === 0 && <p className="dim rd-library-empty">No effect matches that.</p>
          )}
          <button
            type="button"
            className="rd-library-tile rd-library-code"
            data-roving-item=""
            data-lib-tile="true"
            onClick={onWriteCode}
          >
            <span className="rd-library-code-icon" aria-hidden="true">
              <Code size={22} />
            </span>
            <span className="rd-library-name">New HTML effect</span>
          </button>
        </div>
      </div>
      {problem && (
        <ErrorState compact className="rd-library-problem" error={problem} />
      )}
    </div>
  );
}
