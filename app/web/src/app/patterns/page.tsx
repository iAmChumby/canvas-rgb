import type { Metadata } from "next";
import { PatternEditorPage } from "@/views/patterns/PatternEditorPage";

export const metadata: Metadata = { title: "Patterns" };

export default function Page() {
  return <PatternEditorPage />;
}
