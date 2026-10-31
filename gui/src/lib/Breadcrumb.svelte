<script lang="ts">
  import type { Route } from "./types";

  export let route: Route;
  /** Disables navigation (e.g. while a mod layer is being applied). */
  export let locked = false;
  export let onHome: () => void;
  export let onGame: () => void;
</script>

<nav class="breadcrumb">
  <button
    class="crumb"
    class:active={route.screen === "home"}
    disabled={locked || route.screen === "home"}
    on:click={onHome}
  >
    Игры
  </button>
  {#if route.screen !== "home"}
    <span class="sep">›</span>
    <button
      class="crumb"
      class:active={route.screen === "game"}
      disabled={locked || route.screen === "game"}
      on:click={onGame}
    >
      {route.game.name}
    </button>
  {/if}
  {#if route.screen === "profile"}
    <span class="sep">›</span>
    <button class="crumb active" disabled>{route.profile.name}</button>
  {/if}
</nav>

<style>
  .breadcrumb {
    display: flex;
    align-items: center;
    gap: 0.2rem;
    min-width: 0;
  }
  .crumb {
    background: transparent;
    border: none;
    padding: 0.2rem 0.4rem;
    color: inherit;
    opacity: 0.6;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 22rem;
  }
  .crumb:disabled {
    cursor: default;
  }
  .crumb.active,
  .crumb.active:disabled {
    opacity: 1;
    font-weight: 600;
    color: var(--accent);
  }
  .crumb:not(:disabled):hover {
    opacity: 1;
    text-decoration: underline;
  }
  .sep {
    opacity: 0.4;
  }
</style>
