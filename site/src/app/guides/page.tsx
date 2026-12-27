import type { Metadata } from "next";
import Link from "next/link";
import { ArrowUpRight, Code, DownloadSimple, Fan, Lifebuoy, Shuffle, Sparkle, SquaresFour, Trash } from "@phosphor-icons/react/ssr";
import { guides, pageByUrl } from "../../lib/docs-data.mjs";
import { docsMetadata } from "../../lib/docs-meta";
import { PageActions } from "../../components/docs/PageActions";

const page = pageByUrl.get("/guides")!;
export const metadata: Metadata = { ...docsMetadata(page), title: "Guides / canvas-rgb" };

const LOOKS = {
  install: [DownloadSimple, "a3"],
  "first-scene": [SquaresFour, "a1"],
  effects: [Sparkle, "a2"],
  fans: [Fan, "a1"],
  "from-signalrgb": [Shuffle, "a5"],
  troubleshooting: [Lifebuoy, "a3"],
  uninstall: [Trash, "a2"],
  "porting-from-signalrgb": [Code, "a5"],
} as const;

export default function GuidesHomePage() {
  return (
    <div className="c-wrap docs-home" data-page="home">
      <section className="c-section">
        <div className="c-kicker">
          <span className="led" /> Guides
        </div>
        <h1 className="c-title">Guides</h1>
        <p className="c-lead">{page.summary}</p>
        <PageActions mdPath={page.mdPath} />
      </section>
      <section className="c-section">
        <div className="c-cards">
          {guides.map((guide) => {
            const [Icon, tone] = LOOKS[guide.slug as keyof typeof LOOKS] ?? [Sparkle, "a1"];
            return (
              <Link className="c-card" href={guide.url} key={guide.slug}>
                <span className="c-card-icon" data-c={tone}>
                  <Icon size={18} aria-hidden="true" />
                </span>
                <b>{guide.title}</b>
                <small>{guide.summary}</small>
                <ArrowUpRight size={16} className="icon" aria-hidden="true" />
              </Link>
            );
          })}
        </div>
      </section>
    </div>
  );
}
