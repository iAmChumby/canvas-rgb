import type { Metadata } from "next";
import { CreditsView } from "@/views/CreditsView";

export const metadata: Metadata = { title: "Credits" };

export default function Page() {
  return <CreditsView />;
}
