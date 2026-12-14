<script lang="ts">
  import { dismiss } from "./dismiss";

  export let supported: boolean;
  export let hasProfile: boolean;
  export let layerPresent: boolean;
  export let disabled = false;
  export let onPlayVanilla: () => void;
  export let onReapply: () => void;
  export let onNewProfile: () => void;
  export let onDeleteProfile: () => void;
  export let onRemoveLayer: () => void;

  let open = false;

  function pick(action: () => void) {
    open = false;
    action();
  }
</script>

<div class="more">
  <button class="skew" title="Ещё" aria-haspopup="menu" aria-expanded={open} {disabled} on:click={() => (open = !open)}>
    <span>⋯</span>
  </button>
  {#if open}
    <div class="menu" role="menu" use:dismiss={() => (open = false)}>
      <button role="menuitem" on:click={() => pick(onPlayVanilla)}>▶ Играть без модов</button>
      {#if supported}
        <button role="menuitem" disabled={!hasProfile} on:click={() => pick(onReapply)}>↻ Переприменить моды</button>
        <hr />
        <button role="menuitem" on:click={() => pick(onNewProfile)}>+ Новый профиль</button>
        <button role="menuitem" class="danger" disabled={!hasProfile} on:click={() => pick(onDeleteProfile)}
          >Удалить профиль</button
        >
        <hr />
        <button role="menuitem" class="danger" disabled={!layerPresent} on:click={() => pick(onRemoveLayer)}
          >Убрать моды из игры</button
        >
      {/if}
    </div>
  {/if}
</div>

<style>
  .more {
    position: relative;
    display: flex;
  }
  .more > .skew {
    padding: 0 1rem;
    font-size: 1.2rem;
  }
  .menu {
    top: calc(100% + 8px);
    right: 0;
  }
</style>
