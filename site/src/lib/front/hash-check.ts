/**
 * Pure SHA-256 paste-check helper for the "Check the installer" disclosure.
 * Accepts a bare 64-character hex string in any case, or a full `Get-FileHash` output line.
 */

export type HashCheckStatus = "empty" | "match" | "mismatch" | "invalid";

export const extractHex64 = (input: string): string | null => {
  const trimmed = input.trim();
  if (!trimmed) return null;
  if (/^[0-9a-f]{64}$/i.test(trimmed)) return trimmed.toLowerCase();
  const token = /\b([0-9a-f]{64})\b/i.exec(trimmed);
  return token?.[1] ? token[1].toLowerCase() : null;
};

export const compareInstallerHash = (
  pasted: string,
  expectedSha256: string,
): HashCheckStatus => {
  if (!pasted.trim()) return "empty";
  const got = extractHex64(pasted);
  if (!got) return "invalid";
  return got === expectedSha256.trim().toLowerCase() ? "match" : "mismatch";
};
