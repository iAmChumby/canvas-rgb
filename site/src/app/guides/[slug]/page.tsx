import type { Metadata } from "next";
import { guides, pageByUrl } from "../../../lib/docs-data.mjs";
import { docsMetadata } from "../../../lib/docs-meta";
import { ReadingPage } from "../../../components/docs/ReadingPage";

export const dynamicParams = false;

export function generateStaticParams() {
  return guides.map((guide) => ({ slug: guide.slug }));
}

type Props = { params: Promise<{ slug: string }> };

export async function generateMetadata({ params }: Props): Promise<Metadata> {
  const page = pageByUrl.get(`/guides/${(await params).slug}`)!;
  return { ...docsMetadata(page), title: `${page.title} / canvas-rgb guides` };
}

export default async function GuidePage({ params }: Props) {
  const page = pageByUrl.get(`/guides/${(await params).slug}`)!;
  return <ReadingPage page={page} breadcrumb={["Guides", page.title]} pages={guides} />;
}
