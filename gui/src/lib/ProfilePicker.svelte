<script lang="ts">
  import { dismiss } from "./dismiss";
  import type { ProfileSummary } from "./types";

  export let profiles: ProfileSummary[];
  export let current: ProfileSummary | null;
  export let disabled = false;
  /** The «new profile» form is shown; the ⋯ menu sets it too. */
  export let creating = false;
  export let onSelect: (p: ProfileSummary) => void;
  export let onCreate: (name: string) => Promise<void>;

  let open = false;
  let name = "";
  let saving = false;

  $: showForm = creating || profiles.length === 0;

  async function submit() {
    const n = name.trim();
    if (!n || saving) return;
    saving = true;
    try {
      await onCreate(n);
      name = "";
      creating = false;
    } catch {
      // The launcher shows the error; keep the typed name for a retry.
    } finally {
      saving = false;
    }
  }
</script>

<div class="picker">
  {#if profiles.length > 0}
    <button class="select" {disabled} aria-expanded={open} on:click={() => (open = !open)}>
      <span class="label">Профиль:</span>
      <b>{current?.name ?? "—"}</b>
      <span class="caret">▾</span>
    </button>
    {#if open}
      <div class="menu list" role="menu" use:dismiss={() => (open = false)}>
        {#each profiles as p (p.path)}
          <button
            role="menuitemradio"
            aria-checked={p.path === current?.path}
            on:click={() => {
              open = false;
              if (p.path !== current?.path) onSelect(p);
            }}
          >
            <span class="check">{p.path === current?.path ? "✓" : ""}</span>{p.name}
          </button>
        {/each}
        <hr />
        <button
          role="menuitem"
          on:click={() => {
            open = false;
            creating = true;
          }}>+ Новый профиль</button
        >
      </div>
    {/if}
  {/if}

  {#if showForm}
    <form class="create" on:submit|preventDefault={submit}>
      {#if profiles.length === 0}
        <p class="muted">У этой игры ещё нет профилей. Создайте первый, чтобы добавить моды.</p>
      {/if}
      <div class="row">
        <!-- svelte-ignore a11y_autofocus -->
        <input type="text" placeholder="Имя профиля" bind:value={name} disabled={disabled || saving} autofocus />
        <button class="skew secondary" type="submit" disabled={disabled || saving || !name.trim()}>
          <span>{saving ? "Создаю…" : "Создать"}</span>
        </button>
        {#if profiles.length > 0}
          <button class="cancel" type="button" title="Отмена" on:click={() => (creating = false)}>✕</button>
        {/if}
      </div>
    </form>
  {/if}
</div>

<style>
  .picker {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  .select {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 100%;
    padding: 0.6rem 0.85rem;
    border-radius: 3px;
    border: 1px solid var(--border);
    background: var(--row);
    text-align: left;
  }
  .select:hover:not(:disabled) {
    border-color: var(--cyan);
  }
  .label {
    color: var(--fg-muted);
  }
  .caret {
    margin-left: auto;
    color: var(--fg-muted);
  }
  .list {
    top: calc(100% + 4px);
    left: 0;
    right: 0;
  }
  .check {
    display: inline-block;
    width: 1.3em;
    color: var(--cyan);
  }
  .create p {
    margin: 0 0 0.5rem;
  }
  .row {
    display: flex;
    gap: 0.6rem;
    align-items: center;
  }
  .row input {
    flex: 1;
    min-width: 0;
  }
  .cancel {
    border: 0;
    background: transparent;
    color: var(--fg-muted);
  }
</style>
