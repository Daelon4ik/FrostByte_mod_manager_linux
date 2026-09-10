<script lang="ts">
  import type { Route } from "./types";

  export let route: Route;
  export let onHome: () => void;
  export let onGame: () => void;

  $: gameLabel = route.screen === "home" ? "game" : route.game.name;
  $: profileLabel = route.screen === "profile" ? route.profile.name : "profile";
</script>

<nav class="breadcrumb">
  <button class="crumb" class:active={route.screen === "home"} on:click={onHome}>
    home
  </button>
  <span class="sep">→</span>
  <button
    class="crumb"
    class:active={route.screen === "game"}
    disabled={route.screen === "home"}
    on:click={onGame}
  >
    {gameLabel}
  </button>
  <span class="sep">→</span>
  <button class="crumb" class:active={route.screen === "profile"} disabled>
    {profileLabel}
  </button>
</nav>

<style>
  .breadcrumb {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    font-size: 0.95rem;
  }
  .crumb {
    background: transparent;
    border: none;
    padding: 0.2rem 0.4rem;
    color: inherit;
    opacity: 0.55;
    cursor: pointer;
  }
  .crumb:disabled {
    cursor: default;
  }
  .crumb.active {
    opacity: 1;
    font-weight: 600;
    color: var(--accent);
  }
  .crumb:not(:disabled):hover {
    opacity: 1;
  }
  .sep {
    opacity: 0.4;
  }
</style>
