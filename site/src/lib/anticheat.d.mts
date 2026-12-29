export interface AnticheatEntry {
  game: string;
  anticheat: string;
  checked: string;
  canvas: string;
  pawnio: string;
  openrgb: string;
  running: string[];
  result: string;
}

export interface AnticheatRow {
  game: string;
  anticheat: string;
  checked: string;
  canvas: string;
  pawnio: string;
  openrgb: string;
  running: string;
  result: string;
}

export function validateAnticheatEntries(
  entries: unknown,
  options?: { today?: string },
): AnticheatEntry[];

export function hasAnticheatEntries(entries: unknown): boolean;

export function formatAnticheatRows(entries: readonly AnticheatEntry[]): AnticheatRow[];
