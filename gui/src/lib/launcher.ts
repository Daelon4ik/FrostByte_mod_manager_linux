// What the launcher screen decides from the profile and the game's status,
// kept out of the components so it can be tested without a window.

import type { GameStatus, ModView, ProfileView } from "./types";

export type Tone = "ok" | "warn" | "muted";
export type PlayMode = "with-mods" | "vanilla";

export function displayName(m: ModView): string {
  return m.name ?? m.id;
}

/** The mod-layer status tile. A hint, not a block: «Играть» applies first. */
export function layerBadge(view: ProfileView | null, status: GameStatus | null): { tone: Tone; label: string } {
  const applied = status?.applied ?? null;
  if (view && applied?.fingerprint === view.fingerprint) return { tone: "ok", label: "моды применены" };
  if (view && applied?.profile_path === view.path) return { tone: "warn", label: "изменён после применения" };
  if (status?.foreign_layer) return { tone: "warn", label: "чужой мод-слой" };
  return { tone: "muted", label: "не применены" };
}

export function profileSummary(view: ProfileView): { enabled: number; total: number; assets: number } {
  const enabled = view.mods.filter((m) => m.enabled);
  return {
    enabled: enabled.length,
    total: view.mods.length,
    assets: enabled.reduce((sum, m) => sum + m.asset_count, 0),
  };
}

/** «Играть» launches with mods only when there's something to apply. */
export function playMode(view: ProfileView | null, supported: boolean): PlayMode {
  return supported && view?.mods.some((m) => m.enabled) ? "with-mods" : "vanilla";
}

/** Why «Играть» can't run right now, or null. */
export function blockReason(a: { mode: PlayMode; running: boolean; view: ProfileView | null }): string | null {
  if (a.running) return "Игра запущена.";
  if (a.mode === "vanilla" || !a.view) return null;
  const enabled = a.view.mods.filter((m) => m.enabled);
  const missing = enabled.filter((m) => !m.file_exists);
  if (missing.length > 0) {
    return `Не найдены файлы включённых модов: ${missing.map(displayName).join(", ")}.`;
  }
  const unreadable = enabled.filter((m) => m.file_exists && m.parse_error);
  if (unreadable.length > 0) {
    return `Не читаются включённые моды: ${unreadable.map(displayName).join(", ")} — выключите или удалите их.`;
  }
  return null;
}
