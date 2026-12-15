<script lang="ts">
  // Main screen for one game. App mounts a fresh instance per game
  // ({#key}), so everything here starts clean when the game changes.
  import { onDestroy } from "svelte";
  import { convertFileSrc, invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import CoverStrip from "./CoverStrip.svelte";
  import ModsPanel from "./ModsPanel.svelte";
  import MoreMenu from "./MoreMenu.svelte";
  import ProfilePicker from "./ProfilePicker.svelte";
  import SidePanel from "./SidePanel.svelte";
  import { blockReason, latestOnly, layerBadge, modsButton, playMode, profileSummary } from "./launcher";
  import { pickSaved } from "./prefs";
  import type {
    AppliedState,
    ApplyProgress,
    ApplyReport,
    GameArt,
    GameInfo,
    GameStatus,
    ProfileSummary,
    ProfileView,
  } from "./types";
  import { errText, plural, statusPoller } from "./util";

  export let game: GameInfo;
  export let games: GameInfo[];
  export let art: Record<string, GameArt>;
  export let modsOpen: boolean;
  /** Path of the profile last chosen for this game (from prefs). */
  export let savedProfilePath: string | undefined;
  export let onProfileChosen: (path: string) => void;
  export let onSelectGame: (g: GameInfo) => void;
  export let onCloseMods: () => void;
  /** True while applying/launching — App locks game switching and the top bar. */
  export let onBusyChange: (busy: boolean) => void;
  /** For the top bar's «МОДЫ» button: count, or null + why it's disabled. */
  export let onModsInfo: (info: { count: number | null; disabledReason: string | null }) => void;

  let profiles: ProfileSummary[] = [];
  let profile: ProfileSummary | null = null;
  let view: ProfileView | null = null;

  let status: GameStatus | null = null;
  let statusError: string | null = null;

  /** A profile mutation is in flight. */
  let busy = false;
  let applying = false;
  let launching = false;
  let progress: ApplyProgress | null = null;
  let message: string | null = null;
  let error: string | null = null;
  /** Result of the last apply on this screen (for the unresolved list). */
  let lastApplied: AppliedState | null = null;
  /** The «new profile» form is open (from the picker or the ⋯ menu). */
  let creatingProfile = false;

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

  $: supported = status?.install_supported ?? game.install_supported;
  $: running = status?.running ?? false;
  $: mode = playMode(view, supported);
  $: reason = blockReason({ mode, running, view, pendingProfile: supported && !!profile });
  $: badge = layerBadge(view, status);
  $: summary = view ? profileSummary(view) : null;
  $: locked = busy || applying || launching;
  $: onBusyChange(applying || launching);
  $: onModsInfo(modsButton({ supported, hasProfile: !!profile, view }));

  $: gameArt = art[game.app_id];
  $: heroUrl = gameArt?.hero ? convertFileSrc(gameArt.hero) : null;
  $: logoUrl = gameArt?.logo ? convertFileSrc(gameArt.logo) : null;
  $: coverUrl = (g: GameInfo) => (art[g.app_id]?.cover ? convertFileSrc(art[g.app_id].cover!) : null);

  $: playLabel = applying
    ? (progress?.stage ?? "Подготовка…")
    : launching
      ? "Запускаю…"
      : running
        ? "Игра запущена"
        : "▶ Играть";

  // ---------------------------------------------------------- profiles

  async function refreshProfiles(preferPath?: string) {
    if (!game.install_supported) return;
    try {
      profiles = await invoke<ProfileSummary[]>("list_profiles", { gameId: game.app_id });
    } catch (e) {
      error = errText(e);
      profiles = [];
    }
    const next = pickSaved(profiles, (p) => p.path, preferPath ?? profile?.path ?? savedProfilePath);
    if (next?.path !== profile?.path || !view) await selectProfile(next);
  }

  /** Profile loads/edits in flight; only the latest may set `view`. */
  const loads = latestOnly();

  async function selectProfile(p: ProfileSummary | null) {
    profile = p;
    view = null;
    if (!p) return;
    onProfileChosen(p.path);
    await reloadView();
  }

  /** Reloads the current profile's view, keeping the old one until it arrives. */
  async function reloadView() {
    if (!profile) return;
    const token = loads.next();
    try {
      const v = await invoke<ProfileView>("load_profile_view", { path: profile.path });
      if (loads.isCurrent(token)) view = v;
    } catch (e) {
      if (loads.isCurrent(token)) error = errText(e);
    }
  }

  // ---------------------------------------------------- apply / launch

  /** Runs apply_profile; false (with `error` set) on failure or cancel. */
  async function apply(force: boolean): Promise<boolean> {
    if (!profile) return false;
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
    error = null;
    lastApplied = null;
    let unlisten: UnlistenFn | null = null;
    try {
      unlisten = await listen<ApplyProgress>("apply-progress", (e) => (progress = e.payload));
      const report = await invoke<ApplyReport>("apply_profile", { profilePath: profile.path, force });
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

  async function launch(withMods: boolean) {
    launching = true;
    try {
      await invoke("launch_game", { appId: game.app_id, gamePath: game.install_dir, withMods });
      const note = withMods ? "Игра запускается через Steam с модами…" : "Игра запускается через Steam без модов…";
      message = `${message ?? ""} ${note}`.trim();
    } catch (e) {
      error = errText(e);
    } finally {
      launching = false;
      poller.refresh();
    }
  }

  /** A profile edit (toggle/move/add/remove); the backend returns the fresh view. */
  async function mutate(cmd: string, args: Record<string, unknown> = {}) {
    if (!profile) return;
    busy = true;
    error = null;
    const token = loads.next();
    try {
      const v = await invoke<ProfileView>(cmd, { path: profile.path, ...args });
      if (loads.isCurrent(token)) view = v;
    } catch (e) {
      error = errText(e);
      // Resync controls the user already flipped (e.g. a checkbox).
      await reloadView();
    } finally {
      busy = false;
    }
  }

  async function addMods() {
    const selected = await open({ multiple: true, filters: [{ name: "Frosty mod", extensions: ["fbmod"] }] });
    if (!selected || selected.length === 0) return;
    await mutate("add_mods_to_profile", { fbmodPaths: selected });
  }

  /** Runs a one-off action with the screen locked; errors land in `error`. */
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

  async function createProfile(name: string) {
    error = null;
    try {
      const created = await invoke<ProfileSummary>("create_profile", {
        gameId: game.app_id,
        gamePath: game.install_dir,
        name,
      });
      await refreshProfiles(created.path);
    } catch (e) {
      error = errText(e);
      throw e; // keep the form open with the typed name
    }
  }

  async function deleteProfile() {
    if (!profile) return;
    const doomed = profile;
    const ok = await ask(`Удалить профиль «${doomed.name}»? Сами файлы .fbmod не удаляются.`, {
      title: "Удалить профиль",
      kind: "warning",
      okLabel: "Удалить",
      cancelLabel: "Отмена",
    });
    if (!ok) return;
    await run(async () => {
      await invoke("delete_profile", { path: doomed.path });
      profile = null;
      view = null;
      await refreshProfiles();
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

  async function playVanilla() {
    if (running || locked) return;
    message = null;
    error = null;
    await launch(false);
  }

  async function play() {
    if (reason || locked) return;
    message = null;
    error = null;
    if (mode === "with-mods" && !(await apply(false))) return;
    await launch(mode === "with-mods");
  }

  refreshProfiles();
</script>

<section class="launcher">
  {#if heroUrl}
    <div class="art" style="background-image: url('{heroUrl}')"></div>
  {:else}
    <div class="art livery"></div>
  {/if}
  <div class="shade"></div>

  <SidePanel
    {game}
    {logoUrl}
    {badge}
    {summary}
    {supported}
    {running}
    {locked}
    play={{ label: playLabel, disabled: locked || !!reason, progress: applying ? progress : null }}
    blockText={applying || running ? null : reason}
    {message}
    error={error ?? (statusError ? `Не удалось получить состояние игры: ${statusError}` : null)}
    unresolved={lastApplied?.content_unresolved ?? []}
    onPlay={play}
    onDismiss={() => {
      message = null;
      error = null;
      lastApplied = null;
    }}
  >
    <svelte:fragment slot="profile">
      <ProfilePicker
        {profiles}
        current={profile}
        disabled={locked}
        bind:creating={creatingProfile}
        onSelect={(p) => {
          message = null;
          error = null;
          lastApplied = null;
          selectProfile(p);
        }}
        onCreate={createProfile}
      />
    </svelte:fragment>
    <svelte:fragment slot="more">
      <MoreMenu
        {supported}
        hasProfile={!!profile}
        layerPresent={status?.layer_present ?? false}
        disabled={locked || running}
        onPlayVanilla={playVanilla}
        onReapply={() => void apply(true)}
        onNewProfile={() => (creatingProfile = true)}
        onDeleteProfile={deleteProfile}
        onRemoveLayer={removeLayer}
      />
    </svelte:fragment>
  </SidePanel>

  {#if modsOpen && supported && view}
    <ModsPanel
      {view}
      {locked}
      onClose={onCloseMods}
      onToggle={(index, enabled) => mutate("set_mod_enabled", { modIndex: index, enabled })}
      onRemove={(index) => mutate("remove_mod_from_profile", { modIndex: index })}
      onAdd={addMods}
      onMoveTo={(index, position) => mutate("set_mod_position", { modIndex: index, position })}
      onStep={(index, direction) => mutate("move_mod", { modIndex: index, direction })}
    />
  {/if}

  <CoverStrip
    {games}
    selectedId={game.app_id}
    {coverUrl}
    hidden={modsOpen}
    disabled={applying || launching}
    onSelect={onSelectGame}
  />
</section>

<style>
  .launcher {
    position: relative;
    flex: 1;
    overflow: hidden;
  }
  .art {
    position: absolute;
    inset: 0;
    background-size: cover;
    background-position: 70% center;
  }
  .shade {
    position: absolute;
    inset: 0;
    background: var(--art-shade);
    pointer-events: none;
  }
</style>
