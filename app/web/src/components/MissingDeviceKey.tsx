import { Question } from "@phosphor-icons/react";
import { ButtonLink } from "@/components/Button";

/** The way from a device list to Help's checklist, for the device that is not in it (#800). */
export function MissingDeviceKey({ variant = "ghost" }: { variant?: "ghost" | "primary" }) {
  return (
    <ButtonLink href="/help/#checklist" size="sm" variant={variant} icon={<Question size={14} />}>
      Why isn&apos;t my device here?
    </ButtonLink>
  );
}
