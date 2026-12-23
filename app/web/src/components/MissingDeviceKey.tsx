import { Question } from "@phosphor-icons/react";
import { ButtonLink } from "@/components/Button";

/** The quiet way from a device list to Help's checklist, for the device that is not in it (#800). */
export function MissingDeviceKey() {
  return (
    <div className="missing-device-key">
      <ButtonLink href="/help/#checklist" size="sm" variant="ghost" icon={<Question size={14} />}>
        Why isn&apos;t my device here?
      </ButtonLink>
    </div>
  );
}
