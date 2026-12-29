import type { Metadata } from "next";
import { DisplaysView } from "@/views/DisplaysView";

export const metadata: Metadata = { title: "Displays" };

export default function Page() {
  return <DisplaysView />;
}
