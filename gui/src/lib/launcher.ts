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

/**
 * Why «Играть» can't run right now, or null. `pendingProfile`: a profile is
 * selected but its view isn't loaded (still loading, or failed) — launching
 * then would silently skip the profile's mods.
 */
export function blockReason(a: {
  mode: PlayMode;
  running: boolean;
  view: ProfileView | null;
  pendingProfile?: boolean;
}): string | null {
  if (a.running) return "Игра запущена.";
  if (a.pendingProfile && !a.view) return "Профиль не загружен.";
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

/**
 * The top bar's «МОДЫ» button. A `disabledReason` means mods are
 * unavailable (the panel should close); a null count with no reason is just
 * a profile (re)loading.
 */
export function modsButton(a: {
  supported: boolean;
  hasProfile: boolean;
  view: ProfileView | null;
}): { count: number | null; disabledReason: string | null } {
  if (!a.supported) return { count: null, disabledReason: "Установка модов для этой игры пока не поддерживается." };
  if (!a.hasProfile) return { count: null, disabledReason: "Сначала создайте профиль." };
  return { count: a.view ? profileSummary(a.view).enabled : null, disabledReason: null };
}

/** Tags async loads so only the most recently started one may apply its result. */
export function latestOnly() {
  let current = 0;
  return {
    next: () => ++current,
    isCurrent: (token: number) => token === current,
  };
}
