import type { Metadata } from "next";
import { UpdatesView } from "@/views/UpdatesView";

export const metadata: Metadata = { title: "Updates" };

export default function Page() {
  return <UpdatesView />;
}
