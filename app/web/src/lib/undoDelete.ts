// An Undo of a delete writes the deleted document back under its old name. Another window or the
// command line may have saved a new one under that name meanwhile, and a plain write would replace
// it without a word (#473).

import { ApiFailure } from "@/lib/errors";

/**
 * Resolves while the document is still gone, and throws the sentence to show when there is one
 * again. `read` reads it from the daemon, which answers 404 for one that is gone.
 */
export async function stillGone(read: () => Promise<unknown>, name: string): Promise<void> {
  try {
    await read();
  } catch (e) {
    if (e instanceof ApiFailure && e.status === 404) return;
    throw e;
  }
  throw new Error(`There is a new ${name} now, so the deleted one was not put back.`);
}
