<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";
  import type { Profile, ProfileSummary, SteamGame } from "./types";

  export let game: SteamGame;
  export let profile: ProfileSummary;

  let data: Profile | null = null;
  let loading = false;
  let error: string | null = null;
  let launching = false;
  let launchMessage: string | null = null;

  async function refresh() {
    loading = true;
    error = null;
    try {
      data = await invoke<Profile>("load_profile", { path: profile.path });
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  $: sortedMods = data
    ? data.mods
        .map((mod, index) => ({ mod, index }))
        .sort((a, b) => a.mod.order - b.mod.order)
    : [];

  async function addMod() {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Frosty mod", extensions: ["fbmod"] }],
    });
    if (typeof selected !== "string") return;
    error = null;
    try {
      data = await invoke<Profile>("add_mod_to_profile", {
        path: profile.path,
        fbmodPath: selected,
      });
    } catch (e) {
      error = String(e);
    }
  }

  async function removeMod(index: number) {
    error = null;
    try {
      data = await invoke<Profile>("remove_mod_from_profile", {
        path: profile.path,
        modIndex: index,
      });
    } catch (e) {
      error = String(e);
    }
  }

  async function toggleMod(index: number, enabled: boolean) {
    error = null;
    try {
      data = await invoke<Profile>("set_mod_enabled", {
        path: profile.path,
        modIndex: index,
        enabled,
      });
    } catch (e) {
      error = String(e);
    }
  }

  async function moveMod(index: number, direction: number) {
    error = null;
    try {
      data = await invoke<Profile>("move_mod", {
        path: profile.path,
        modIndex: index,
        direction,
      });
    } catch (e) {
      error = String(e);
    }
  }

  async function launch() {
    launching = true;
    launchMessage = null;
    error = null;
    try {
      await invoke("launch_game", { appId: game.app_id });
      launchMessage = "Игра запускается через Steam…";
    } catch (e) {
      error = String(e);
    } finally {
      launching = false;
    }
  }

  refresh();
</script>

<section>
  <h2>{profile.name}</h2>
  <p class="path">{profile.path}</p>

  {#if error}
    <p class="error">{error}</p>
  {/if}

  {#if loading}
    <p>Загружаю…</p>
  {:else if data}
    <div class="toolbar">
      <button on:click={addMod}>Добавить мод…</button>
      <button class="launch" on:click={launch} disabled={launching}>
        {launching ? "Запускаю…" : "Запустить игру"}
      </button>
    </div>
    {#if launchMessage}
      <p class="note">{launchMessage}</p>
    {/if}
    <p class="disclaimer">
      Install-engine ещё не реализован (см. ROADMAP, фаза 1) — запуск
      открывает игру через Steam как обычно, моды пока физически не
      применяются к игре.
    </p>

    {#if sortedMods.length === 0}
      <p class="empty">В профиле нет модов.</p>
    {:else}
      <table>
        <thead>
          <tr>
            <th></th>
            <th>Мод</th>
            <th>Файл</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {#each sortedMods as { mod, index } (index)}
            <tr class:disabled={!mod.enabled}>
              <td>
                <input
                  type="checkbox"
                  checked={mod.enabled}
                  on:change={(e) =>
                    toggleMod(index, (e.target as HTMLInputElement).checked)}
                />
              </td>
              <td>{mod.id}</td>
              <td class="source">{mod.source}</td>
              <td class="actions">
                <button on:click={() => moveMod(index, -1)} title="Раньше">↑</button>
                <button on:click={() => moveMod(index, 1)} title="Позже">↓</button>
                <button on:click={() => removeMod(index)} title="Удалить">✕</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  .path {
    font-family: monospace;
    font-size: 0.85em;
    opacity: 0.7;
    margin-top: -0.4rem;
  }
  .toolbar {
    display: flex;
    gap: 0.5rem;
  }
  .launch {
    background: var(--accent);
    color: white;
    border-color: var(--accent);
  }
  .disclaimer {
    font-size: 0.8em;
    opacity: 0.65;
    max-width: 60ch;
  }
  .note {
    font-size: 0.85em;
    color: var(--accent);
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    text-align: left;
    padding: 0.4rem 0.6rem;
    border-bottom: 1px solid var(--border);
  }
  tr.disabled {
    opacity: 0.5;
  }
  .source {
    font-family: monospace;
    font-size: 0.8em;
    opacity: 0.7;
  }
  .actions {
    display: flex;
    gap: 0.25rem;
  }
  .actions button {
    padding: 0.2rem 0.5rem;
  }
  .error {
    color: #e05a5a;
  }
  .empty {
    opacity: 0.7;
  }
</style>
