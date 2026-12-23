"use client";

import { useId, useMemo, useState, type CSSProperties, type MouseEvent } from "react";
import { ErrorState } from "@/components/ErrorState";
import { Panel } from "@/components/Panel";
import { openExternal } from "@/lib/host";
import { useInlinePlace } from "@/lib/useInlinePlace";
import {
  groupByArea,
  issueUrl,
  noteDate,
  parseRelease,
  type Inline,
  type NoteItem,
} from "@/lib/releaseNotes";
import type { WhatsNewRelease } from "@/lib/releaseHistory";

/** What a changelog heading means, as a token: the mark beside the section's name. */
function sectionTone(title: string): string {
  const t = title.toLowerCase();
  if (t.startsWith("add")) return "var(--ok)";
  if (t.startsWith("fix")) return "var(--warn)";
  if (t.startsWith("remov") || t.startsWith("deprecat") || t.startsWith("secur")) return "var(--down)";
  return "var(--work)";
}

/**
 * Opens an address outside the app. The opener can refuse — the tray's plugin may be missing, or
 * the address may be one it will not take — and that must not leave a rejected promise behind.
 * The person pressed a link and nothing opened, so the item says so under itself.
 */
type Open = (url: string) => void;

const LINK_FAILED = "The link could not be opened in your browser. Press it again.";

/** An issue reference: the address is real, and a press opens it in the person's browser. */
function issueLink(open: Open, number: number, className: string, text: string, key: string | number) {
  return (
    <a
      key={key}
      className={className}
      href={issueUrl(number)}
      aria-label={`Issue #${number} on GitHub`}
      onClick={(e: MouseEvent<HTMLAnchorElement>) => {
        e.preventDefault();
        open(issueUrl(number));
      }}
    >
      {text}
    </a>
  );
}

/** One item's words: text, `code`, **bold**, a link, or an issue reference. Never markup. */
function Runs({ parts, open }: { parts: Inline[]; open: Open }) {
  return (
    <>
      {parts.map((p, i) => {
        switch (p.kind) {
          case "code":
            return <code key={i}>{p.text}</code>;
          case "strong":
            return <strong key={i}>{p.text}</strong>;
          case "link":
            return (
              <a
                key={i}
                className="notes-link"
                href={p.href}
                onClick={(e: MouseEvent<HTMLAnchorElement>) => {
                  e.preventDefault();
                  open(p.href);
                }}
              >
                {p.text}
              </a>
            );
          case "issue":
            // The key is the run's place in the sentence, not the issue number: two runs of the
            // same issue in one sentence would otherwise share a key.
            return issueLink(open, p.number, "notes-issue fig", p.text, i);
          default:
            return <span key={i}>{p.text}</span>;
        }
      })}
    </>
  );
}

/**
 * One bullet: the sentence, and the issues behind it in their own column, so a list can be
 * scanned down its right edge instead of read through.
 */
function NoteRow({ item }: { item: NoteItem }) {
  const [failed, setFailed] = useState(false);
  const inPlace = useInlinePlace();
  const open: Open = (url) => {
    setFailed(false);
    void openExternal(url).catch(() => inPlace(undefined, LINK_FAILED, () => setFailed(true)));
  };
  return (
    <li className="notes-item">
      <span className="notes-text">
        <Runs parts={item.parts} open={open} />
      </span>
      {item.refs.length > 0 && (
        <span className="notes-refs">
          {item.refs.map((n, i) => issueLink(open, n, "notes-ref fig", `#${n}`, i))}
        </span>
      )}
      {failed && (
        <ErrorState compact message={LINK_FAILED} />
      )}
    </li>
  );
}

/**
 * The What's new notes of one release, as the tray hands them over (#365): the release's version
 * and date as a heading, then one labelled section per changelog heading, each item with its
 * issue links set apart. Every word is drawn as React text, so a line that contains HTML shows
 * that HTML as words.
 *
 * The body alone, so a run of releases (#595) can share one panel.
 */
function ReleaseBody({
  version,
  date,
  notes,
}: {
  /** The release's version, when the notes carry no version heading of their own. */
  version: string;
  /** Its date from the release feed, `YYYY-MM-DD…`, when the notes carry no date. */
  date?: string | null;
  notes: string;
}) {
  const id = useId();
  const release = useMemo(() => parseRelease(notes), [notes]);
  const shown = release.version ?? version;
  const when = noteDate(release.date ?? date);

  if (release.sections.length === 0) {
    return <p className="mute">No notes were published for {version}.</p>;
  }

  return (
    <>
      <div className="notes-release">
        <h3 className="notes-version fig">{shown}</h3>
        {when && (
          <time className="notes-date fig" dateTime={when.iso}>
            {when.text}
          </time>
        )}
      </div>
      {release.sections.map((section, i) => (
        <section
          key={`${section.title}-${i}`}
          className="notes-sec"
          style={{ "--tone": sectionTone(section.title) } as CSSProperties}
          aria-labelledby={`${id}-${i}`}
        >
          <h4 className="notes-sec-title" id={`${id}-${i}`}>
            <span className="notes-sec-name">{section.title}</span>
          </h4>
          <div className="notes-groups">
            {groupByArea(section.items).map((group, gi) => (
              <div className="notes-group" key={group.area ?? `none-${gi}`}>
                {group.area && <div className="notes-area fig">{group.area}</div>}
                <ul className="notes-list">
                  {group.items.map((item, j) => (
                    <NoteRow key={j} item={item} />
                  ))}
                </ul>
              </div>
            ))}
          </div>
        </section>
      ))}
    </>
  );
}

/** The What's new panel of one release: the heading and sections in one card. */
export function WhatsNewPanel({
  version,
  date,
  notes,
}: {
  version: string;
  date?: string | null;
  notes: string;
}) {
  return (
    <Panel title="What's new">
      <ReleaseBody version={version} date={date} notes={notes} />
    </Panel>
  );
}

/**
 * What's new after an update that skipped releases (#595): one release after another, newest
 * first, each under its own version and date, all in one card. One release is drawn exactly as
 * the single-release panel, and none draws nothing (the page keeps its old view).
 */
export function WhatsNewHistory({ releases }: { releases: WhatsNewRelease[] }) {
  const first = releases[0];
  if (!first) return null;
  if (releases.length === 1) {
    return <WhatsNewPanel version={first.version} date={first.date} notes={first.notes} />;
  }
  return (
    <Panel title="What's new">
      {releases.map((release, i) => (
        <section className="notes-history-release" key={`${release.version}-${i}`}>
          <ReleaseBody version={release.version} date={release.date} notes={release.notes} />
        </section>
      ))}
    </Panel>
  );
}
