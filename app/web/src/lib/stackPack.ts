// Helpers for exporting and importing one-file Stack Packs (`.canvas-stack.json`, #1165).
// All parsing and error inspection lives here (not in views) so error handling stays uniform.

import { ApiFailure } from "@/lib/errors";
import type { StackPack } from "@/proto/StackPack";

export const STACK_PACK_EXTENSION = ".canvas-stack.json";
export const STACK_PACK_FORMAT = "canvas-rgb-stack";
export const STACK_PACK_MAX_BYTES = 4 * 1024 * 1024;

/** Builds a clean download file name for an exported stack. */
export function stackExportFileName(name: string): string {
  const cleaned = name
    .trim()
    .replace(/[^A-Za-z0-9._ -]+/g, "-")
    .replace(/\.+$/, "")
    .trim();
  const base = cleaned.length > 0 ? cleaned : "stack";
  return `${base}${STACK_PACK_EXTENSION}`;
}

/** True when a picked or dropped file should be routed to the Stack Pack importer. */
export function isStackPackFileName(fileName: string): boolean {
  const lower = fileName.toLowerCase();
  return lower.endsWith(STACK_PACK_EXTENSION) || lower.endsWith(".json");
}

/** True when parsed JSON carries the Stack Pack format marker. */
export function looksLikeStackPack(value: unknown): value is StackPack {
  return (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    (value as Record<string, unknown>).format === STACK_PACK_FORMAT
  );
}

/**
 * Parses a `.canvas-stack.json` file into a candidate `StackPack`.
 * Never executes any HTML inside the file; failures return a plain `ApiFailure`.
 */
export function parseStackPackText(fileName: string, text: string): StackPack {
  if (text.length > STACK_PACK_MAX_BYTES) {
    throw new ApiFailure(
      413,
      "validation",
      `${fileName} is too large to be a stack file (the limit is 4 MB).`,
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(text.replace(/^\uFEFF/, ""));
  } catch {
    throw new ApiFailure(
      0,
      "parse",
      `${fileName} is not a canvas-rgb stack file (it is not valid JSON).`,
    );
  }
  if (!looksLikeStackPack(parsed)) {
    throw new ApiFailure(
      422,
      "validation",
      `${fileName} is not a canvas-rgb stack file.`,
    );
  }
  return parsed;
}
