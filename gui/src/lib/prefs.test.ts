import { describe, expect, test } from "vitest";
import { DEFAULT_PREFS, loadPrefs, pickSaved, resolveTheme, savePrefs, type Prefs } from "./prefs";

function memoryStorage(initial?: string) {
  const map = new Map<string, string>();
  if (initial !== undefined) map.set("modmgr.prefs", initial);
  return {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
  };
}

describe("loadPrefs", () => {
  test("empty storage gives defaults", () => {
    expect(loadPrefs(memoryStorage())).toEqual(DEFAULT_PREFS);
  });

  test("broken JSON gives defaults without throwing", () => {
    expect(loadPrefs(memoryStorage("{not json"))).toEqual(DEFAULT_PREFS);
  });

  test("fields of the wrong type fall back to defaults", () => {
    const s = memoryStorage('{"theme":"neon","lastGameId":5,"lastProfileByGame":[]}');
    expect(loadPrefs(s)).toEqual(DEFAULT_PREFS);
  });

  test("valid fields are kept, missing ones defaulted", () => {
    expect(loadPrefs(memoryStorage('{"theme":"light"}'))).toEqual({ ...DEFAULT_PREFS, theme: "light" });
  });

  test("round-trips through savePrefs", () => {
    const s = memoryStorage();
    const prefs: Prefs = { theme: "dark", lastGameId: "1222680", lastProfileByGame: { "1222680": "/p/Default.toml" } };
    savePrefs(s, prefs);
    expect(loadPrefs(s)).toEqual(prefs);
  });
});

test("resolveTheme follows the system only for 'system'", () => {
  expect(resolveTheme("system", true)).toBe("dark");
  expect(resolveTheme("system", false)).toBe("light");
  expect(resolveTheme("light", true)).toBe("light");
  expect(resolveTheme("dark", false)).toBe("dark");
});

describe("pickSaved", () => {
  const items = [{ id: "a" }, { id: "b" }];
  const key = (x: { id: string }) => x.id;

  test("returns the saved item", () => {
    expect(pickSaved(items, key, "b")).toEqual({ id: "b" });
  });

  test("falls back to the first item when the saved one is gone", () => {
    expect(pickSaved(items, key, "gone")).toEqual({ id: "a" });
    expect(pickSaved(items, key, null)).toEqual({ id: "a" });
  });

  test("returns null for an empty list", () => {
    expect(pickSaved([], key, "a")).toBeNull();
  });
});
