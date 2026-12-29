const REQUIRED_STRING_FIELDS = [
  "game",
  "anticheat",
  "checked",
  "canvas",
  "pawnio",
  "openrgb",
  "result",
];

const DATE_RE = /^(\d{4})-(\d{2})-(\d{2})$/;

function isRealIsoDate(value) {
  const m = DATE_RE.exec(value);
  if (!m) return false;
  const year = Number(m[1]);
  const month = Number(m[2]);
  const day = Number(m[3]);
  const dt = new Date(Date.UTC(year, month - 1, day));
  return (
    dt.getUTCFullYear() === year &&
    dt.getUTCMonth() === month - 1 &&
    dt.getUTCDate() === day
  );
}

/**
 * Validates anticheat check entries. Fails on missing/empty fields, malformed or future
 * dates, empty `running` lists, or duplicate game names.
 */
export function validateAnticheatEntries(entries, options = {}) {
  if (!Array.isArray(entries)) {
    throw new Error("site/content/anticheat.json must be a JSON array");
  }
  const today = options.today ?? new Date().toISOString().slice(0, 10);
  if (!isRealIsoDate(today)) {
    throw new Error(`invalid reference date: ${today}`);
  }

  const seenGames = new Set();
  const out = [];

  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      throw new Error(`anticheat entry ${i} must be an object`);
    }

    for (const field of REQUIRED_STRING_FIELDS) {
      const value = entry[field];
      if (typeof value !== "string" || value.trim().length === 0) {
        throw new Error(`anticheat entry ${i} is missing or has an empty "${field}" field`);
      }
    }

    const checked = entry.checked.trim();
    if (!isRealIsoDate(checked)) {
      throw new Error(`anticheat entry ${i} has a malformed "checked" date: ${checked}`);
    }
    if (checked > today) {
      throw new Error(`anticheat entry ${i} has a future "checked" date: ${checked} (today is ${today})`);
    }

    if (
      !Array.isArray(entry.running) ||
      entry.running.length === 0 ||
      entry.running.some((item) => typeof item !== "string" || item.trim().length === 0)
    ) {
      throw new Error(`anticheat entry ${i} must have a non-empty "running" array of strings`);
    }

    const gameKey = entry.game.trim().toLowerCase();
    if (seenGames.has(gameKey)) {
      throw new Error(`duplicate game in anticheat list: ${entry.game}`);
    }
    seenGames.add(gameKey);

    out.push({
      game: entry.game.trim(),
      anticheat: entry.anticheat.trim(),
      checked,
      canvas: entry.canvas.trim(),
      pawnio: entry.pawnio.trim(),
      openrgb: entry.openrgb.trim(),
      running: entry.running.map((item) => item.trim()),
      result: entry.result.trim(),
    });
  }

  return out;
}

/** True only when at least one checked game is listed. */
export function hasAnticheatEntries(entries) {
  return Array.isArray(entries) && entries.length > 0;
}

/** Formats validated entries into table row objects, newest check first. */
export function formatAnticheatRows(entries) {
  return [...entries]
    .sort((a, b) => b.checked.localeCompare(a.checked) || a.game.localeCompare(b.game))
    .map((entry) => ({
      game: entry.game,
      anticheat: entry.anticheat,
      checked: entry.checked,
      canvas: entry.canvas,
      pawnio: entry.pawnio,
      openrgb: entry.openrgb,
      running: entry.running.join(", "),
      result: entry.result,
    }));
}
