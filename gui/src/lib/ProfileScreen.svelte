<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import type {
    ApplyProgress,
    ApplyReport,
    AppliedState,
    GameInfo,
    GameStatus,
    ModView,
    ProfileSummary,
    ProfileView,
  } from "./types";
  import UnresolvedList from "./UnresolvedList.svelte";
  import { errText, plural, statusPoller } from "./util";

  export let game: GameInfo;
  export let profile: ProfileSummary;
  /** Called with true while applying/launching so the app can lock navigation. */
  export let onBusyChange: (busy: boolean) => void = () => {};

  let view: ProfileView | null = null;
  let loading = false;
  let error: string | null = null;

  let status: GameStatus | null = null;
  let statusError: string | null = null;

  /** A profile mutation (toggle/move/add/remove) is in flight. */
  let busy = false;
  let applying = false;
  let launching = false;
  let progress: ApplyProgress | null = null;
  let message: string | null = null;
  /** State returned by the last apply in this screen (for the unresolved list). */
  let lastApplied: AppliedState | null = null;

  const poller = statusPoller(
    game.install_dir,
    game.app_id,
    (s) => (status = s),
    (e) => (statusError = e),
  );
  onDestroy(() => {
    poller.stop();
    onBusyChange(false);
  });

  $: onBusyChange(applying || launching);
  $: locked = busy || applying || launching;
  $: supported = status?.install_supported ?? game.install_supported;
  $: running = status?.running ?? false;
  $: missing = view?.mods.filter((m) => m.enabled && !m.file_exists) ?? [];
  $: unreadable = view?.mods.filter((m) => m.enabled && m.file_exists && m.parse_error) ?? [];
  $: applied = status?.applied ?? null;
  $: isApplied = !!view && applied?.fingerprint === view.fingerprint;
  $: changedSinceApply = !!view && !isApplied && applied?.profile_path === view.path;
  $: blockReason = !supported
    ? "Установка модов для этой игры пока не поддерживается."
    : running
      ? "Игра запущена — закройте её, чтобы применить моды."
      : missing.length > 0
        ? `Не найдены файлы включённых модов: ${missing.map(displayName).join(", ")}.`
        : unreadable.length > 0
          ? `Не читаются включённые моды: ${unreadable.map(displayName).join(", ")} — выключите или удалите их.`
          : null;
  $: canApply = !!view && !locked && !blockReason;

  function displayName(m: ModView): string {
    return m.name ?? m.id;
  }

  async function loadView() {
    loading = true;
    try {
      view = await invoke<ProfileView>("load_profile_view", { path: profile.path });
    } catch (e) {
      error = errText(e);
    } finally {
      loading = false;
    }
  }

  async function mutate(cmd: string, args: Record<string, unknown> = {}) {
    busy = true;
    error = null;
    try {
      view = await invoke<ProfileView>(cmd, { path: profile.path, ...args });
    } catch (e) {
      error = errText(e);
      // Resync controls (e.g. a checkbox the user already flipped).
      await loadView();
    } finally {
      busy = false;
    }
  }

  async function addMods() {
    const selected = await open({
      multiple: true,
      filters: [{ name: "Frosty mod", extensions: ["fbmod"] }],
    });
    if (!selected || selected.length === 0) return;
    await mutate("add_mods_to_profile", { fbmodPaths: selected });
  }

  /** Runs apply_profile; returns false (with `error` set) on failure or cancel. */
  async function apply(force: boolean): Promise<boolean> {
    if (status?.foreign_layer) {
      const ok = await ask(
        "В игре установлен мод-слой, созданный не этим лаунчером (например, Frosty) " +
          "или изменённый вручную. Он будет заменён. Продолжить?",
        { title: "Заменить мод-слой", kind: "warning", okLabel: "Заменить", cancelLabel: "Отмена" },
      );
      if (!ok) return false;
    }
    applying = true;
    progress = null;
    message = null;
    lastApplied = null;
    error = null;
    let unlisten: UnlistenFn | null = null;
    try {
      unlisten = await listen<ApplyProgress>("apply-progress", (e) => (progress = e.payload));
      const report = await invoke<ApplyReport>("apply_profile", {
        profilePath: profile.path,
        force,
      });
      const s = report.state;
      const sb = s.superbundles_patched.length;
      message = report.skipped
        ? "Мод-слой уже актуален."
        : `Применено ${s.assets_patched} ${plural(s.assets_patched, "ассет", "ассета", "ассетов")} ` +
          `в ${sb} ${plural(sb, "супербандле", "супербандлах", "супербандлах")}.`;
      lastApplied = s;
      return true;
    } catch (e) {
      error = errText(e);
      return false;
    } finally {
      unlisten?.();
      applying = false;
      progress = null;
      poller.refresh();
    }
  }

  async function launchWithMods() {
    if (!(await apply(false))) return;
    launching = true;
    try {
      await invoke("launch_game", {
        appId: game.app_id,
        gamePath: game.install_dir,
        withMods: true,
      });
      message = `${message ?? ""} Игра запускается через Steam с модами…`.trim();
    } catch (e) {
      error = errText(e);
    } finally {
      launching = false;
      poller.refresh();
    }
  }

  loadView();
</script>

<section>
  <header>
    <div class="title-row">
      <h2>{profile.name}</h2>
      {#if view && supported}
        {#if isApplied}
          <span class="badge ok">Применён</span>
        {:else if changedSinceApply}
          <span class="badge warn">Изменён после применения</span>
        {:else}
          <span class="badge muted">Не применён</span>
        {/if}
      {/if}
      {#if running}
        <span class="badge ok">Игра запущена</span>
      {/if}
    </div>
    <p class="mono">{profile.path}</p>
  </header>

  {#if error}
    <p class="error">{error}</p>
  {/if}
  {#if statusError}
    <p class="error">Не удалось получить состояние игры: {statusError}</p>
  {/if}

  {#if loading && !view}
    <p class="muted">Загружаю…</p>
  {:else if view}
    <div class="toolbar">
      <button on:click={addMods} disabled={locked}>Добавить моды…</button>
      <span class="spacer"></span>
      {#if supported}
        <button
          class="ghost"
          on:click={() => apply(true)}
          disabled={!canApply}
          title="Пересобрать мод-слой, даже если он уже актуален"
        >
          Переприменить
        </button>
        <button on:click={() => apply(false)} disabled={!canApply}>Применить</button>
        <button class="primary" on:click={launchWithMods} disabled={!canApply}>
          {launching ? "Запускаю…" : "Запустить с модами"}
        </button>
      {/if}
    </div>

    {#if blockReason && !applying}
      <p class="hint">{blockReason}</p>
    {/if}

    {#if applying}
      <div class="card progress">
        <div class="progress-head">
          <span>{progress?.stage ?? "Подготовка…"}</span>
          {#if progress && progress.total > 0}
            <span class="muted">{progress.current} / {progress.total}</span>
          {/if}
        </div>
        {#if progress && progress.total > 0}
          <progress max={progress.total} value={progress.current}></progress>
        {:else}
          <progress></progress>
        {/if}
        {#if progress?.detail}
          <div class="mono detail" title={progress.detail}>{progress.detail}</div>
        {/if}
      </div>
    {/if}

    {#if message}
      <p class="ok">{message}</p>
    {/if}
    {#if lastApplied}
      <UnresolvedList items={lastApplied.content_unresolved} />
    {/if}

    {#if view.mods.length === 0}
      <p class="muted">В профиле нет модов — добавьте файлы .fbmod.</p>
    {:else}
      <table>
        <colgroup>
          <col class="c-check" />
          <col />
          <col class="c-assets" />
          <col class="c-actions" />
        </colgroup>
        <thead>
          <tr>
            <th></th>
            <th>Мод <span class="muted small">(ниже — приоритетнее)</span></th>
            <th class="num">Ассеты</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {#each view.mods as m, i (m.index)}
            <tr class:off={!m.enabled}>
              <td>
                <input
                  type="checkbox"
                  checked={m.enabled}
                  disabled={locked}
                  title={m.enabled ? "Выключить" : "Включить"}
                  on:change={(e) =>
                    mutate("set_mod_enabled", {
                      modIndex: m.index,
                      enabled: e.currentTarget.checked,
                    })}
                />
              </td>
              <td class="info">
                <div class="name-line">
                  <b>{displayName(m)}</b>
                  {#if m.version}<span class="muted">{m.version}</span>{/if}
                  {#if m.category}<span class="badge">{m.category}</span>{/if}
                </div>
                {#if m.description}
                  <div class="desc" title={m.description}>{m.description}</div>
                {/if}
                <div class="mono src" title={m.source}>{m.source}</div>
                {#if !m.file_exists}
                  <div class="row-warn danger">файл не найден</div>
                {/if}
                {#if m.parse_error}
                  <div class="row-warn danger">не удалось прочитать: {m.parse_error}</div>
                {/if}
                {#if m.conflicts_with.length > 0}
                  <div class="row-warn">пересекается с: {m.conflicts_with.join(", ")}</div>
                {/if}
                {#if m.overridden_assets > 0}
                  <div class="row-warn">
                    {m.overridden_assets}
                    {plural(
                      m.overridden_assets,
                      "ассет перекрыт",
                      "ассета перекрыты",
                      "ассетов перекрыто",
                    )} модами ниже
                  </div>
                {/if}
              </td>
              <td class="num">
                {m.file_exists && !m.parse_error ? m.asset_count : "—"}
              </td>
              <td>
                <div class="row-actions">
                  <button
                    class="icon"
                    title="Раньше (меньший приоритет)"
                    disabled={locked || i === 0}
                    on:click={() => mutate("move_mod", { modIndex: m.index, direction: -1 })}
                    >↑</button
                  >
                  <button
                    class="icon"
                    title="Позже (больший приоритет)"
                    disabled={locked || i === view.mods.length - 1}
                    on:click={() => mutate("move_mod", { modIndex: m.index, direction: 1 })}
                    >↓</button
                  >
                  <button
                    class="icon danger"
                    title="Убрать из профиля"
                    disabled={locked}
                    on:click={() => mutate("remove_mod_from_profile", { modIndex: m.index })}
                    >✕</button
                  >
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    <p class="disclaimer">
      «Применить» перезаписывает папку <code>ModData/Default</code> в каталоге игры,
      заменяя любой предыдущий мод-слой — в том числе собранный Frosty. Игра читает этот
      слой, только если запустить её кнопкой «Запустить с модами» (параметр
      <code>-dataPath</code>). «Запустить без модов» на экране игры запускает ванильную
      версию.
    </p>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  p {
    margin: 0;
  }
  .title-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }
  header .mono {
    margin-top: 0.15rem;
  }
  .small {
    font-size: 0.8em;
    font-weight: normal;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem;
  }
  .spacer {
    flex: 1;
  }
  .hint {
    font-size: 0.85em;
    color: var(--warn);
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }
  .progress-head {
    display: flex;
    justify-content: space-between;
    gap: 0.5rem;
  }
  progress {
    width: 100%;
    accent-color: var(--accent);
  }
  .detail {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
  }
  .c-check {
    width: 2rem;
  }
  .c-assets {
    width: 4.5rem;
  }
  .c-actions {
    width: 6.8rem;
  }
  th,
  td {
    text-align: left;
    vertical-align: top;
    padding: 0.4rem 0.4rem;
    border-bottom: 1px solid var(--border);
  }
  th {
    font-weight: 600;
    font-size: 0.9em;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  tr.off .info,
  tr.off .num {
    opacity: 0.5;
  }
  .info {
    min-width: 0;
  }
  .name-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem;
  }
  .desc {
    font-size: 0.85em;
    opacity: 0.8;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .src {
    font-size: 0.75em;
  }
  .row-warn {
    font-size: 0.8em;
    color: var(--warn);
  }
  .row-warn.danger {
    color: var(--danger);
  }
  .row-actions {
    display: flex;
    gap: 0.2rem;
    justify-content: flex-end;
  }
  .disclaimer {
    font-size: 0.8em;
    opacity: 0.65;
  }
  code {
    font-size: 0.95em;
  }
</style>
