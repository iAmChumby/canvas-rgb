import type { Metadata } from "next";
import { FansView } from "@/views/FansView";

export const metadata: Metadata = { title: "Fans" };

export default function Page() {
  return <FansView />;
}
