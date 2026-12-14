<script lang="ts">
  import type { GameInfo } from "./types";

  export let games: GameInfo[];
  export let selectedId: string;
  export let coverUrl: (g: GameInfo) => string | null;
  export let hidden = false;
  export let disabled = false;
  export let onSelect: (g: GameInfo) => void;
</script>

<nav class="strip" class:hidden aria-label="Игры">
  {#each games as g (g.app_id)}
    {@const url = coverUrl(g)}
    <button
      class="cover"
      class:sel={g.app_id === selectedId}
      title={g.name}
      aria-current={g.app_id === selectedId}
      {disabled}
      on:click={() => g.app_id !== selectedId && onSelect(g)}
    >
      {#if url}
        <img src={url} alt={g.name} draggable="false" />
      {:else}
        <span class="fallback livery">{g.name}</span>
      {/if}
    </button>
  {/each}
</nav>

<style>
  .strip {
    position: absolute;
    right: 22px;
    bottom: 18px;
    z-index: 5;
    max-width: 48%;
    display: flex;
    align-items: flex-end;
    gap: 12px;
    padding: 6px;
    overflow-x: auto;
  }
  .strip.hidden {
    display: none;
  }
  .cover {
    flex-shrink: 0;
    width: 64px;
    height: 96px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    overflow: hidden;
    background: transparent;
    opacity: 0.65;
    box-shadow: 0 6px 16px rgba(0, 0, 0, 0.6);
    transition: opacity 0.15s;
  }
  .cover:hover:not(:disabled) {
    opacity: 1;
  }
  .cover.sel {
    width: 84px;
    height: 126px;
    opacity: 1;
    outline: 2px solid var(--pink);
    outline-offset: 3px;
  }
  .cover:disabled {
    cursor: default;
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .fallback {
    display: flex;
    align-items: flex-end;
    width: 100%;
    height: 100%;
    padding: 6px;
    font-family: var(--font-display);
    font-weight: 700;
    font-size: 10px;
    line-height: 1.2;
    text-align: left;
    text-shadow: 0 1px 2px #000;
  }
</style>
