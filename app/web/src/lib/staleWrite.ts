// The editor's half of the Conflicts flow (#473): telling a stale write apart from every other
// 409, and naming the words a page says when another window saved first.
//
// A `PUT` on a stack, a pattern, a fan profile or the settings names the `rev` it was made from
// (`?expected_rev=N`). When another window saved that document first the daemon answers `409`
// with `error: "stale"` and the document as it is now (`StaleWrite<T>`); a taken name, a document
// in use and a busy daemon keep `409` with `error: "conflict"`. The `error` code decides, never
// the status alone, so one helper answers "is this a stale write, and what does the daemon hold?"
// for all four editors instead of four copies of the check.

import { ApiFailure } from "@/lib/errors";
import type { StaleWrite } from "@/proto/StaleWrite";

/** What a page says when another window saved the document first. */
export const CONFLICT_MESSAGE = "Changed in another window";

/** What a page says when the document it was writing was removed in another window. */
export function removedMessage(subject: string): string {
  return `That ${subject} was removed in another window`;
}

/** The daemon's `error` code for a stale write. */
const STALE = "stale";

/**
 * The daemon's answer when `e` is a stale write: `409` whose `error` is `"stale"`. Every other
 * `409` (a name taken, in use, busy) is not one, so a save can still say what it always said.
 * `current` is the document as it is now, or `null` when it was removed in another window.
 */
export function staleWriteOf<T>(e: unknown): StaleWrite<T> | null {
  if (!(e instanceof ApiFailure) || e.status !== 409 || e.code !== STALE) return null;
  const body = e.body as Partial<StaleWrite<T>> | undefined;
  return {
    error: STALE,
    message: typeof body?.message === "string" && body.message.length > 0 ? body.message : e.message,
    current: body !== null && typeof body === "object" && "current" in body ? (body.current ?? null) : null,
  };
}

/**
 * The path of a write that names the revision it was made from. A save that knows no rev (a
 * brand-new document, or one this window has never saved) sends none: an absent `expected_rev`
 * means "no check", which every daemon understands, older ones by ignoring the query.
 */
export function writeQuery(path: string, expectedRev?: number): string {
  return expectedRev === undefined ? path : `${path}?expected_rev=${expectedRev}`;
}
