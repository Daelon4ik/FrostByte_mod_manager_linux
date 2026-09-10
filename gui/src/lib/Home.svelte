<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { SteamGame } from "./types";

  export let onSelect: (game: SteamGame) => void;

  let games: SteamGame[] = [];
  let loading = false;
  let error: string | null = null;

  async function refresh() {
    loading = true;
    error = null;
    try {
      games = await invoke<SteamGame[]>("list_games");
    } catch (e) {
      error = String(e);
      games = [];
    } finally {
      loading = false;
    }
  }

  refresh();
</script>

<section>
  <div class="header">
    <h2>Выберите игру</h2>
    <button on:click={refresh} disabled={loading}>
      {loading ? "Сканирую…" : "Обновить"}
    </button>
  </div>

  {#if error}
    <p class="error">{error}</p>
  {:else if !loading && games.length === 0}
    <p class="empty">Frostbite-игры не найдены.</p>
  {:else}
    <ul class="games">
      {#each games as game (game.app_id)}
        <li>
          <button class="game-row" on:click={() => onSelect(game)}>
            <span class="name">{game.name}</span>
            <span class="path">{game.install_dir}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }
  .header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .games {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
  }
  .game-row {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.15rem;
    padding: 0.6rem 0.8rem;
    text-align: left;
  }
  .name {
    font-weight: 600;
  }
  .path {
    font-family: monospace;
    font-size: 0.8em;
    opacity: 0.7;
  }
  .error {
    color: #e05a5a;
  }
  .empty {
    opacity: 0.7;
  }
</style>
