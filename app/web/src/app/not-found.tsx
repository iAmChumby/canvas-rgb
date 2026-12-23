"use client";

import { useRouter } from "next/navigation";
import { FilmSlate } from "@phosphor-icons/react";
import { ErrorState } from "@/components/ErrorState";
import s from "@/components/CrashScreen.module.css";

/** An address the editor has no page for (#886). */
export default function NotFound() {
  const router = useRouter();
  return (
    <div className={s.screen}>
      <ErrorState
        message="There is no page at this address."
        hint="Your lights and fans are as you left them. Go to Scenes, or pick another page."
        retryLabel="Go to Scenes"
        retryIcon={FilmSlate}
        onRetry={() => router.push("/")}
      />
    </div>
  );
}
