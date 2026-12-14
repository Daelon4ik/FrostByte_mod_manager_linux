<script lang="ts">
  import { dismiss } from "./dismiss";

  /** Enabled-mod count on the «МОДЫ» button; null disables the button. */
  export let modsCount: number | null;
  export let modsOpen: boolean;
  /** Tooltip explaining why «МОДЫ» is disabled. */
  export let modsDisabledReason: string | null = null;
  export let theme: "dark" | "light";
  /** An apply/launch is running: mods and the settings menu are locked. */
  export let locked = false;
  export let onToggleMods: () => void;
  export let onToggleTheme: () => void;
  export let onRefreshGames: () => void;

  let settingsOpen = false;
</script>

<header class="topbar livery">
  <span class="title">EA Mod Manager</span>

  <div class="actions">
    <button
      class="skew secondary mods"
      class:on={modsOpen}
      disabled={modsCount === null || locked}
      title={modsCount === null ? (modsDisabledReason ?? "") : modsOpen ? "Скрыть моды" : "Показать моды"}
      aria-pressed={modsOpen}
      on:click={onToggleMods}
    >
      <span>Моды {#if modsCount !== null}<b class="count">{modsCount}</b>{/if}</span>
    </button>

    <button
      class="icon"
      title={theme === "dark" ? "Светлый режим" : "Тёмный режим"}
      on:click={onToggleTheme}>{theme === "dark" ? "☾" : "☀"}</button
    >

    <div class="settings">
      <button
        class="icon"
        title="Настройки"
        disabled={locked}
        aria-expanded={settingsOpen}
        on:click={() => (settingsOpen = !settingsOpen)}>⚙</button
      >
      {#if settingsOpen}
        <div class="menu" role="menu" use:dismiss={() => (settingsOpen = false)}>
          <button
            role="menuitem"
            on:click={() => {
              settingsOpen = false;
              onRefreshGames();
            }}>Обновить список игр</button
          >
        </div>
      {/if}
    </div>
  </div>
</header>

<style>
  .topbar {
    position: relative;
    z-index: 30;
    height: var(--topbar-h);
    display: flex;
    align-items: center;
    padding: 0 0.6rem 0 1rem;
    flex-shrink: 0;
  }
  .title {
    font-family: var(--font-display);
    font-weight: 800;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.6);
  }
  .actions {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .mods {
    padding: 0.25rem 1rem;
    color: #fff;
    background: rgba(11, 11, 16, 0.6);
    box-shadow: 0 0 14px rgba(46, 197, 255, 0.35);
  }
  .mods.on {
    color: #0b0b10;
    background: var(--cyan);
  }
  .count {
    background: var(--cyan);
    color: #0b0b10;
    padding: 0 0.4em;
    border-radius: 2px;
  }
  .mods.on .count {
    background: #0b0b10;
    color: var(--cyan);
  }
  .icon {
    width: 2rem;
    height: 2rem;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: #fff;
    font-size: 1.1rem;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.6);
  }
  .icon:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
  }
  .settings {
    position: relative;
  }
  .settings .menu {
    right: 0;
    top: calc(100% + 6px);
  }
</style>
