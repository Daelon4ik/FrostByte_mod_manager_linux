<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { ProfileSummary, SteamGame } from "./types";

  export let game: SteamGame;
  export let onSelectProfile: (profile: ProfileSummary) => void;

  let profiles: ProfileSummary[] = [];
  let loading = false;
  let error: string | null = null;
  let newProfileName = "";
  let creating = false;

  async function refresh() {
    loading = true;
    error = null;
    try {
      profiles = await invoke<ProfileSummary[]>("list_profiles", {
        gameId: game.app_id,
      });
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  async function createProfile() {
    const name = newProfileName.trim();
    if (!name) return;
    creating = true;
    error = null;
    try {
      const profile = await invoke<ProfileSummary>("create_profile", {
        gameId: game.app_id,
        gamePath: game.install_dir,
        name,
      });
      newProfileName = "";
      await refresh();
      onSelectProfile(profile);
    } catch (e) {
      error = String(e);
    } finally {
      creating = false;
    }
  }

  refresh();
</script>

<section>
  <h2>{game.name}</h2>
  <p class="path">{game.install_dir}</p>

  {#if error}
    <p class="error">{error}</p>
  {/if}

  <h3>Профили</h3>
  {#if loading}
    <p>Загружаю…</p>
  {:else if profiles.length === 0}
    <p class="empty">Профилей пока нет — создайте первый ниже.</p>
  {:else}
    <ul class="profiles">
      {#each profiles as profile (profile.path)}
        <li>
          <button class="profile-row" on:click={() => onSelectProfile(profile)}>
            {profile.name}
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  <form class="new-profile" on:submit|preventDefault={createProfile}>
    <input
      type="text"
      placeholder="Название нового профиля"
      bind:value={newProfileName}
      disabled={creating}
    />
    <button type="submit" disabled={creating || !newProfileName.trim()}>
      Создать профиль
    </button>
  </form>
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
  .profiles {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
  }
  .profile-row {
    width: 100%;
    text-align: left;
    padding: 0.5rem 0.8rem;
  }
  .new-profile {
    display: flex;
    gap: 0.5rem;
    margin-top: 0.5rem;
  }
  .new-profile input {
    flex: 1;
    padding: 0.4rem 0.6rem;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--fg);
  }
  .error {
    color: #e05a5a;
  }
  .empty {
    opacity: 0.7;
  }
</style>
