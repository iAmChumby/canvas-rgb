import type { Metadata } from "next";
import { EffectsView } from "@/views/EffectsView";

export const metadata: Metadata = { title: "Effects" };

export default function Page() {
  return <EffectsView />;
}
