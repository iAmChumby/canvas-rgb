import type { Metadata } from "next";
import { HelpView } from "@/views/HelpView";

export const metadata: Metadata = { title: "Help and About" };

export default function Page() {
  return <HelpView />;
}
