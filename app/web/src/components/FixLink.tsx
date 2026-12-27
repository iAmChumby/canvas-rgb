import { Wrench } from "@phosphor-icons/react";
import { ButtonLink } from "@/components/Button";
import { askFix } from "@/lib/fixProblem";
import type { ProblemKind } from "@/proto/ProblemKind";

/** Where the app says something is wrong: to Help, with that problem already being checked (#1140). */
export function FixLink({ problem }: { problem: ProblemKind }) {
  return (
    <ButtonLink href="/help/" size="sm" icon={<Wrench size={15} />} onClick={() => askFix(problem)}>
      Fix a problem
    </ButtonLink>
  );
}
