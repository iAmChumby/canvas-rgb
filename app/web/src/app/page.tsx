import type { Metadata } from "next";
import { ScenesView } from "@/views/scenes/ScenesView";

export const metadata: Metadata = { title: { absolute: "Scenes — canvas-rgb" } };

export default function Page() {
  return <ScenesView />;
}
