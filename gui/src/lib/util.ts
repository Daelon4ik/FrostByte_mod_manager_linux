import { invoke } from "@tauri-apps/api/core";
import type { GameStatus } from "./types";

/** Russian plural form: plural(5, "ассет", "ассета", "ассетов") → "ассетов". */
export function plural(n: number, one: string, few: string, many: string): string {
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 === 1 && mod100 !== 11) return one;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return few;
  return many;
}

/** Unix seconds → local date/time string. */
export function formatTime(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleString("ru-RU", {
    dateStyle: "medium",
    timeStyle: "short",
  });
}

export function errText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

/**
 * Polls `game_status` every `intervalMs`. A `refresh()` requested while a
 * request is in flight is re-run once it finishes, so a refresh right after an
 * action never returns pre-action state. Call `stop()` on destroy.
 */
export function statusPoller(
  gamePath: string,
  appId: string,
  onStatus: (s: GameStatus) => void,
  onError: (e: string | null) => void,
  intervalMs = 3000,
) {
  let inFlight = false;
  let again = false;
  let stopped = false;

  async function refresh(): Promise<void> {
    if (stopped) return;
    if (inFlight) {
      again = true;
      return;
    }
    inFlight = true;
    try {
      const s = await invoke<GameStatus>("game_status", { gamePath, appId });
      if (!stopped) {
        onStatus(s);
        onError(null);
      }
    } catch (e) {
      if (!stopped) onError(errText(e));
    } finally {
      inFlight = false;
    }
    if (again) {
      again = false;
      await refresh();
    }
  }

  const timer = setInterval(() => void refresh(), intervalMs);
  refresh();

  return {
    refresh,
    stop() {
      stopped = true;
      clearInterval(timer);
    },
  };
}
