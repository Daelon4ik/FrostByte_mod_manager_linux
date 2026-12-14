<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import TopBar from "./lib/TopBar.svelte";
  import EmptyState from "./lib/EmptyState.svelte";
  import { loadPrefs, pickSaved, resolveTheme, savePrefs, type Prefs } from "./lib/prefs";
  import type { GameArt, GameInfo } from "./lib/types";
  import { errText } from "./lib/util";

  let prefs: Prefs = loadPrefs(localStorage);
  function updatePrefs(patch: Partial<Prefs>) {
    prefs = { ...prefs, ...patch };
    savePrefs(localStorage, prefs);
  }

  // ---- theme: system by default, ☾/☀ pins it
  const systemQuery = window.matchMedia("(prefers-color-scheme: dark)");
  let systemDark = systemQuery.matches;
  const onSystemChange = (e: MediaQueryListEvent) => (systemDark = e.matches);
  systemQuery.addEventListener("change", onSystemChange);
  onDestroy(() => systemQuery.removeEventListener("change", onSystemChange));
  $: theme = resolveTheme(prefs.theme, systemDark);
  $: document.documentElement.dataset.theme = theme;

  // ---- games
  let games: GameInfo[] = [];
  let art: Record<string, GameArt> = {};
  let loading = false;
  let error: string | null = null;
  let selected: GameInfo | null = null;

  async function refreshGames() {
    loading = true;
    error = null;
    try {
      games = await invoke<GameInfo[]>("list_games");
    } catch (e) {
      error = errText(e);
      games = [];
    } finally {
      loading = false;
    }
    selected = pickSaved(games, (g) => g.app_id, selected?.app_id ?? prefs.lastGameId);
    for (const g of games) {
      if (art[g.app_id]) continue;
      invoke<GameArt>("game_art", { appId: g.app_id })
        .then((a) => (art = { ...art, [g.app_id]: a }))
        .catch(() => {}); // no art just means the livery fallback
    }
  }

  function selectGame(g: GameInfo) {
    selected = g;
    modsOpen = false;
    updatePrefs({ lastGameId: g.app_id });
  }

  // ---- state reported by the launcher screen
  let modsOpen = false;
  let locked = false;
  let modsInfo: { count: number | null; disabledReason: string | null } = { count: null, disabledReason: null };

  refreshGames();
</script>

<main>
  <TopBar
    modsCount={selected ? modsInfo.count : null}
    {modsOpen}
    modsDisabledReason={modsInfo.disabledReason}
    {theme}
    {locked}
    onToggleMods={() => (modsOpen = !modsOpen)}
    onToggleTheme={() => updatePrefs({ theme: theme === "dark" ? "light" : "dark" })}
    onRefreshGames={refreshGames}
  />

  {#if error}
    <EmptyState title="Не удалось найти игры" detail={error} busy={loading} onRetry={refreshGames} />
  {:else if !selected}
    {#if loading}
      <EmptyState title="Ищу игры…" busy onRetry={refreshGames} />
    {:else}
      <EmptyState
        title="Frostbite-игры не найдены"
        detail="Установите игру через Steam и нажмите «Обновить»."
        onRetry={refreshGames}
      />
    {/if}
  {:else}
    <!-- Task 5 replaces this with <Launcher>. -->
    <div class="placeholder">
      <h1>{selected.name}</h1>
      {#each games as g (g.app_id)}
        <button on:click={() => selectGame(g)}>{g.name}</button>
      {/each}
    </div>
  {/if}
</main>

<style>
  main {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  .placeholder {
    padding: 2rem;
  }
</style>
