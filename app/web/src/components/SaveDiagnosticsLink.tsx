import { DownloadSimple } from "@phosphor-icons/react";
import { ButtonLink } from "@/components/Button";

/** Where an error points for a report: Save diagnostics in Help, which hides personal data (#1119). */
export function SaveDiagnosticsLink() {
  return (
    <ButtonLink href="/help/#diag-panel" size="sm" variant="ghost" icon={<DownloadSimple size={15} />}>
      Save diagnostics
    </ButtonLink>
  );
}
