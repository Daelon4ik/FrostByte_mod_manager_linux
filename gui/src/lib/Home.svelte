<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { GameInfo } from "./types";
  import { errText } from "./util";

  export let onSelect: (game: GameInfo) => void;

  let games: GameInfo[] = [];
  let loading = false;
  let error: string | null = null;

  async function refresh() {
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
    <p class="muted">Frostbite-игры не найдены.</p>
  {:else}
    <ul class="games">
      {#each games as game (game.app_id)}
        <li>
          <button class="game-row" on:click={() => onSelect(game)}>
            <span class="name">
              {game.name}
              {#if !game.install_supported}
                <span class="badge warn">установка модов пока не поддерживается</span>
              {/if}
            </span>
            <span class="mono">{game.install_dir}</span>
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
    gap: 0.2rem;
    padding: 0.55rem 0.8rem;
    text-align: left;
  }
  .name {
    font-weight: 600;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }
</style>
