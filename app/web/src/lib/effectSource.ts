// Where the runtime's line numbers fall in an effect file.
//
// The daemon runs each `<script>` body on its own, so the line and column it reports are
// relative to that body, not to the file (`eval_script:<line>:<col>`,
// `crates/canvas-daemon/src/user_effects.rs`). The `<script>` body starts right after the
// tag's `>`, so the body's line 1 is the rest of the tag's own line
// (`crates/canvas-html/src/parse.rs`, `read_text_until`). The editor marks the gutter in the
// file, so it adds the tag's line to the runtime's.
//
// When an effect has several inline `<script>` blocks, load errors prefix the message with
// `script <index>:` (`crates/canvas-html/src/lib.rs`). Both `sourceLineOf` and
// `formatScriptErrorMessage` resolve that index against the document's inline script blocks
// (skipping HTML comments and `<script src=...>` tags, matching `parse.rs`).

export interface ScriptBlock {
  body: string;
  /** 0-based line index of the opening `<script ...>` tag's closing `>`. */
  lineStart: number;
}

/** Every inline `<script>` block in document order, matching `crates/canvas-html/src/parse.rs`. */
export function scriptBlocks(source: string): ScriptBlock[] {
  const lower = source.toLowerCase();
  const blocks: ScriptBlock[] = [];
  let i = 0;
  while (i < source.length) {
    const lt = source.indexOf("<", i);
    if (lt < 0) break;
    if (source.startsWith("<!--", lt)) {
      const end = source.indexOf("-->", lt + 4);
      i = end < 0 ? source.length : end + 3;
      continue;
    }
    if (lower.startsWith("<script", lt)) {
      const afterName = source[lt + 7] ?? "";
      if (afterName === ">" || /\s/.test(afterName) || afterName === "/") {
        const open = source.indexOf(">", lt);
        if (open < 0) break;
        const attrs = source.slice(lt + 7, open);
        const hasSrc = /(?:^|\s)src(?:\s*=|\s|\/|$)/i.test(attrs);
        const close = lower.indexOf("</script", open + 1);
        const closeEnd = close < 0 ? source.length : close;
        if (!hasSrc) {
          blocks.push({
            body: source.slice(open + 1, closeEnd),
            lineStart: source.slice(0, open + 1).split("\n").length - 1,
          });
        }
        if (close < 0) break;
        const closeGt = source.indexOf(">", close + 8);
        i = closeGt < 0 ? source.length : closeGt + 1;
        continue;
      }
    }
    i = lt + 1;
  }
  return blocks;
}

/** The first inline `<script>`'s body, and the 0-based line of the tag that opens it. */
export function scriptBody(source: string): ScriptBlock | null {
  return scriptBlocks(source)[0] ?? null;
}

/** The 0-based inline `<script>` block index from a runtime error message, defaulting to `0`. */
export function scriptIndexOf(message: string): number {
  const match = /\bscript (\d+):/.exec(message);
  return match ? Number(match[1]) : 0;
}

/**
 * The file line (1-based) a runtime's script-relative line falls on. A source with no script
 * block keeps the line it was given.
 */
export function sourceLineOf(source: string, scriptLine: number, blockIndex = 0): number {
  const blocks = scriptBlocks(source);
  const script = blocks[blockIndex] ?? blocks[0];
  return script ? script.lineStart + scriptLine : scriptLine;
}

import { ApiFailure, messageOf } from "@/lib/errors";
import type { EffectError } from "@/proto/EffectError";

/**
 * Rewrites `eval_script:<line>(:<col>)?` in a runtime error message to the file line
 * (`line <fileLine>(:<col>)?`) so the message, badge, and gutter agree (#927).
 */
export function formatScriptErrorMessage(
  source: string,
  message: string,
  scriptLine?: number,
  blockIndex = scriptIndexOf(message),
): string {
  return message.replace(/eval_script:(\d+)(?::(\d+))?/g, (_whole, rawLine: string, rawCol?: string) => {
    const parsedLine = Number(rawLine);
    const line = sourceLineOf(source, Number.isFinite(parsedLine) ? parsedLine : (scriptLine ?? 1), blockIndex);
    return rawCol !== undefined ? `line ${line}:${rawCol}` : `line ${line}`;
  });
}

/**
 * Extracts a 422 load/syntax error from a preview failure, mapping its script line into the
 * edited file (#927). Returns `null` when the failure is not a positioned load error.
 */
export function scriptLoadErrorOf(
  source: string,
  e: unknown,
): { issue: EffectError; fileLine: number } | null {
  if (!(e instanceof ApiFailure) || e.status !== 422 || typeof e.body !== "object" || e.body === null) {
    return null;
  }
  const body = e.body as { line?: unknown; column?: unknown };
  if (typeof body.line !== "number") return null;
  const text = messageOf(e);
  const column = typeof body.column === "number" ? body.column : undefined;
  return {
    issue: { message: text, line: body.line, column },
    fileLine: sourceLineOf(source, body.line, scriptIndexOf(text)),
  };
}

/** Maps a script error's line and message text to the edited file (#927). */
export function mapScriptError(
  source: string,
  issue: EffectError,
): { message: string; line: number | undefined; column: number | undefined } {
  const blockIndex = scriptIndexOf(issue.message);
  return {
    message: formatScriptErrorMessage(source, issue.message, issue.line, blockIndex),
    line: issue.line === undefined ? undefined : sourceLineOf(source, issue.line, blockIndex),
    column: issue.column,
  };
}

/** Returns `issue` with its displayed text mapped to the edited file line (#927). */
export function issueWithFileLine(source: string, issue: EffectError): EffectError {
  return { ...issue, message: mapScriptError(source, issue).message };
}
