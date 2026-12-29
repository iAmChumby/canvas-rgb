import type { Metadata } from "next";
import { PeripheralsView } from "@/views/PeripheralsView";

export const metadata: Metadata = { title: "Peripherals" };

export default function Page() {
  return <PeripheralsView />;
}
