import { describe, expect, test } from "vitest";
import { blockReason, latestOnly, layerBadge, modsButton, playMode, profileSummary } from "./launcher";
import type { AppliedState, GameStatus, ModView, ProfileView } from "./types";

function mod(partial: Partial<ModView>): ModView {
  return {
    index: 0,
    id: "m",
    source: "/m.fbmod",
    enabled: true,
    order: 0,
    file_exists: true,
    name: null,
    version: null,
    category: null,
    description: null,
    asset_count: 0,
    parse_error: null,
    conflicts_with: [],
    overridden_assets: 0,
    ...partial,
  };
}

function view(mods: ModView[], fingerprint = "fp", path = "/p.toml"): ProfileView {
  return { name: "Default", path, game: { id: "1222680", path: "/game" }, mods, fingerprint };
}

function applied(partial: Partial<AppliedState>): AppliedState {
  return {
    profile_path: "/p.toml",
    profile_name: "Default",
    fingerprint: "fp",
    applied_at: 0,
    mods: [],
    assets_patched: 0,
    superbundles_patched: [],
    content_unresolved: [],
    ...partial,
  };
}

function status(partial: Partial<GameStatus>): GameStatus {
  return { install_supported: true, running: false, layer_present: true, applied: null, foreign_layer: false, ...partial };
}

describe("layerBadge", () => {
  const v = view([mod({})]);

  test("this exact mod set is installed", () => {
    expect(layerBadge(v, status({ applied: applied({}) }))).toEqual({ tone: "ok", label: "моды применены" });
  });

  test("this profile's layer, but the set changed since", () => {
    const s = status({ applied: applied({ fingerprint: "old" }) });
    expect(layerBadge(v, s)).toEqual({ tone: "warn", label: "изменён после применения" });
  });

  test("a layer written by another tool", () => {
    expect(layerBadge(v, status({ foreign_layer: true }))).toEqual({ tone: "warn", label: "чужой мод-слой" });
  });

  test("nothing known is not applied", () => {
    expect(layerBadge(v, null)).toEqual({ tone: "muted", label: "не применены" });
    expect(layerBadge(v, status({}))).toEqual({ tone: "muted", label: "не применены" });
    expect(layerBadge(null, status({ applied: applied({}) }))).toEqual({ tone: "muted", label: "не применены" });
  });
});

test("profileSummary counts enabled mods and their assets", () => {
  const v = view([
    mod({ enabled: true, asset_count: 14 }),
    mod({ enabled: true, asset_count: 6 }),
    mod({ enabled: false, asset_count: 9 }),
  ]);
  expect(profileSummary(v)).toEqual({ enabled: 2, total: 3, assets: 20 });
});

describe("playMode", () => {
  test("with mods when the game is supported and a mod is enabled", () => {
    expect(playMode(view([mod({ enabled: true })]), true)).toBe("with-mods");
  });

  test("vanilla with no enabled mods, no profile, or an unsupported game", () => {
    expect(playMode(view([mod({ enabled: false })]), true)).toBe("vanilla");
    expect(playMode(view([mod({ enabled: true })]), false)).toBe("vanilla");
    expect(playMode(null, true)).toBe("vanilla");
  });
});

describe("blockReason", () => {
  test("a selected profile whose view isn't loaded blocks launching", () => {
    expect(blockReason({ mode: "vanilla", running: false, view: null, pendingProfile: true })).toBe(
      "Профиль не загружен.",
    );
  });

  test("a running game blocks any launch", () => {
    expect(blockReason({ mode: "vanilla", running: true, view: null })).toBe("Игра запущена.");
  });

  test("a missing enabled mod file blocks launching with mods", () => {
    const v = view([mod({ file_exists: false, name: "X" })]);
    expect(blockReason({ mode: "with-mods", running: false, view: v })).toMatch(/^Не найдены файлы включённых модов: X/);
  });

  test("an unreadable enabled mod blocks launching with mods", () => {
    const v = view([mod({ parse_error: "bad", name: "Y" })]);
    expect(blockReason({ mode: "with-mods", running: false, view: v })).toMatch(/^Не читаются включённые моды: Y/);
  });

  test("broken but disabled mods don't block", () => {
    const v = view([mod({ enabled: false, file_exists: false, name: "Z" }), mod({ name: "ok" })]);
    expect(blockReason({ mode: "with-mods", running: false, view: v })).toBeNull();
  });

  test("nothing wrong means no reason", () => {
    expect(blockReason({ mode: "with-mods", running: false, view: view([mod({})]) })).toBeNull();
  });
});

describe("modsButton", () => {
  test("unsupported game: disabled with a reason", () => {
    expect(modsButton({ supported: false, hasProfile: true, view: null })).toEqual({
      count: null,
      disabledReason: "Установка модов для этой игры пока не поддерживается.",
    });
  });

  test("no profile: disabled with a reason", () => {
    expect(modsButton({ supported: true, hasProfile: false, view: null })).toEqual({
      count: null,
      disabledReason: "Сначала создайте профиль.",
    });
  });

  test("profile still loading: not a reason to close the panel", () => {
    expect(modsButton({ supported: true, hasProfile: true, view: null })).toEqual({ count: null, disabledReason: null });
  });

  test("loaded profile: enabled-mod count", () => {
    const v = view([mod({ enabled: true }), mod({ enabled: false })]);
    expect(modsButton({ supported: true, hasProfile: true, view: v })).toEqual({ count: 1, disabledReason: null });
  });
});

test("latestOnly: only the most recent request is current", () => {
  const latest = latestOnly();
  const a = latest.next();
  const b = latest.next();
  expect(latest.isCurrent(a)).toBe(false);
  expect(latest.isCurrent(b)).toBe(true);
});
