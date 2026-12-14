// View preferences kept in localStorage: theme, last game, last profile per
// game. Not app data — losing them only resets the view — so anything
// unexpected in storage silently falls back to the defaults.

export type ThemeChoice = "system" | "dark" | "light";

export interface Prefs {
  theme: ThemeChoice;
  lastGameId: string | null;
  /** Steam AppID → path of the last selected profile. */
  lastProfileByGame: Record<string, string>;
}

export const DEFAULT_PREFS: Prefs = { theme: "system", lastGameId: null, lastProfileByGame: {} };

const KEY = "modmgr.prefs";

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

export function loadPrefs(storage: Pick<Storage, "getItem">): Prefs {
  let raw: unknown;
  try {
    raw = JSON.parse(storage.getItem(KEY) ?? "null");
  } catch {
    return { ...DEFAULT_PREFS };
  }
  if (!isRecord(raw)) return { ...DEFAULT_PREFS };
  const theme = raw.theme === "system" || raw.theme === "dark" || raw.theme === "light" ? raw.theme : DEFAULT_PREFS.theme;
  const lastGameId = typeof raw.lastGameId === "string" ? raw.lastGameId : DEFAULT_PREFS.lastGameId;
  const lastProfileByGame: Record<string, string> = {};
  if (isRecord(raw.lastProfileByGame)) {
    for (const [k, v] of Object.entries(raw.lastProfileByGame)) {
      if (typeof v === "string") lastProfileByGame[k] = v;
    }
  }
  return { theme, lastGameId, lastProfileByGame };
}

export function savePrefs(storage: Pick<Storage, "setItem">, prefs: Prefs): void {
  storage.setItem(KEY, JSON.stringify(prefs));
}

export function resolveTheme(choice: ThemeChoice, systemDark: boolean): "dark" | "light" {
  if (choice === "system") return systemDark ? "dark" : "light";
  return choice;
}

/** The item whose key was saved, else the first one, else null. */
export function pickSaved<T>(items: T[], key: (t: T) => string, saved: string | null | undefined): T | null {
  return items.find((t) => key(t) === saved) ?? items[0] ?? null;
}
