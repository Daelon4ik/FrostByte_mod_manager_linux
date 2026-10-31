<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { ask } from "@tauri-apps/plugin-dialog";
  import type { GameInfo, GameStatus, ProfileSummary } from "./types";
  import UnresolvedList from "./UnresolvedList.svelte";
  import { errText, formatTime, plural, statusPoller } from "./util";

  export let game: GameInfo;
  export let onSelectProfile: (profile: ProfileSummary) => void;

  let profiles: ProfileSummary[] = [];
  let loadingProfiles = false;
  let error: string | null = null;
  let message: string | null = null;
  let newProfileName = "";
  let creating = false;

  let status: GameStatus | null = null;
  let statusError: string | null = null;
  /** A launch / layer removal / profile deletion is in flight. */
  let busy = false;

  const poller = statusPoller(
    game.install_dir,
    game.app_id,
    (s) => (status = s),
    (e) => (statusError = e),
  );
  onDestroy(poller.stop);

  $: supported = status?.install_supported ?? game.install_supported;
  $: running = status?.running ?? false;
  $: appliedPath = status?.applied?.profile_path ?? null;

  async function refreshProfiles() {
    loadingProfiles = true;
    try {
      profiles = await invoke<ProfileSummary[]>("list_profiles", {
        gameId: game.app_id,
      });
    } catch (e) {
      error = errText(e);
    } finally {
      loadingProfiles = false;
    }
  }

  async function run(action: () => Promise<void>) {
    busy = true;
    error = null;
    message = null;
    try {
      await action();
    } catch (e) {
      error = errText(e);
    } finally {
      busy = false;
      poller.refresh();
    }
  }

  function launchVanilla() {
    return run(async () => {
      await invoke("launch_game", {
        appId: game.app_id,
        gamePath: game.install_dir,
        withMods: false,
      });
      message = "Игра запускается через Steam без модов…";
    });
  }

  async function removeLayer() {
    const ok = await ask(
      "Удалить папку ModData/Default? Игра вернётся к ванильному состоянию. " +
        "Это удалит и мод-слой, собранный другим инструментом (например, Frosty).",
      { title: "Удалить мод-слой", kind: "warning", okLabel: "Удалить", cancelLabel: "Отмена" },
    );
    if (!ok) return;
    await run(async () => {
      await invoke("remove_mod_layer", { gamePath: game.install_dir });
      message = "Мод-слой удалён.";
    });
  }

  async function deleteProfile(profile: ProfileSummary) {
    const ok = await ask(`Удалить профиль «${profile.name}»? Сами файлы .fbmod не удаляются.`, {
      title: "Удалить профиль",
      kind: "warning",
      okLabel: "Удалить",
      cancelLabel: "Отмена",
    });
    if (!ok) return;
    await run(async () => {
      await invoke("delete_profile", { path: profile.path });
      await refreshProfiles();
    });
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
      onSelectProfile(profile);
    } catch (e) {
      error = errText(e);
    } finally {
      creating = false;
    }
  }

  refreshProfiles();
</script>

<section>
  <header>
    <h2>{game.name}</h2>
    <p class="mono">{game.install_dir}</p>
  </header>

  {#if error}
    <p class="error">{error}</p>
  {/if}

  <div class="card status">
    <div class="status-head">
      <h3>Состояние</h3>
      {#if running}
        <span class="badge ok">Игра запущена</span>
      {/if}
    </div>

    {#if statusError}
      <p class="error">Не удалось получить состояние: {statusError}</p>
    {/if}

    {#if !supported}
      <p class="muted">
        Установка модов для этой игры пока не поддерживается: лаунчер умеет только
        запускать её. Профили можно собрать заранее.
      </p>
    {/if}

    {#if !status}
      {#if !statusError}<p class="muted">Проверяю…</p>{/if}
    {:else if status.applied}
      {@const a = status.applied}
      <p>
        <span class="badge accent">Мод-слой установлен</span>
        профиль <b>{a.profile_name}</b>, {formatTime(a.applied_at)}
      </p>
      <p class="muted small">
        {a.assets_patched}
        {plural(a.assets_patched, "ассет", "ассета", "ассетов")} в
        {a.superbundles_patched.length}
        {plural(a.superbundles_patched.length, "супербандле", "супербандлах", "супербандлах")}
      </p>
      {#if a.mods.length > 0}
        <ol class="mods small">
          {#each a.mods as m}
            <li>{m}</li>
          {/each}
        </ol>
      {:else}
        <p class="muted small">Активных модов нет.</p>
      {/if}
      <UnresolvedList items={a.content_unresolved} />
    {:else if status.foreign_layer}
      <p>
        <span class="badge warn">Чужой мод-слой</span>
        Мод-слой создан не этим лаунчером (например, Frosty) или изменён.
      </p>
    {:else if status.layer_present}
      <p><span class="badge warn">Мод-слой есть</span> но сведений о нём нет.</p>
    {:else}
      <p class="muted">Мод-слой не установлен — игра в ванильном состоянии.</p>
    {/if}

    <div class="actions">
      <button on:click={launchVanilla} disabled={busy || running}>
        Запустить без модов
      </button>
      {#if status?.layer_present}
        <button
          class="danger"
          on:click={removeLayer}
          disabled={busy || running}
          title={running ? "Сначала закройте игру" : "Удалить ModData/Default"}
        >
          Удалить мод-слой
        </button>
      {/if}
    </div>
    {#if message}
      <p class="ok small">{message}</p>
    {/if}
  </div>

  <h3>Профили</h3>
  {#if loadingProfiles && profiles.length === 0}
    <p class="muted">Загружаю…</p>
  {:else if profiles.length === 0}
    <p class="muted">Профилей пока нет — создайте первый ниже.</p>
  {:else}
    <ul class="profiles">
      {#each profiles as profile (profile.path)}
        <li>
          <button class="profile-row" on:click={() => onSelectProfile(profile)}>
            <span>{profile.name}</span>
            {#if profile.path === appliedPath}
              <span class="badge ok">применён</span>
            {/if}
          </button>
          <button
            class="icon danger"
            title="Удалить профиль"
            disabled={busy}
            on:click={() => deleteProfile(profile)}>✕</button
          >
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
  header .mono {
    margin: 0.15rem 0 0;
  }
  p {
    margin: 0;
  }
  .small {
    font-size: 0.85em;
  }
  .status {
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
  }
  .status-head {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .mods {
    margin: 0;
    padding-left: 1.4rem;
    max-height: 7rem;
    overflow-y: auto;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-top: 0.2rem;
  }
  .profiles {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }
  .profiles li {
    display: flex;
    gap: 0.35rem;
  }
  .profile-row {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    text-align: left;
    padding: 0.45rem 0.8rem;
  }
  .new-profile {
    display: flex;
    gap: 0.5rem;
    margin-top: 0.3rem;
  }
  .new-profile input {
    flex: 1;
  }
</style>
