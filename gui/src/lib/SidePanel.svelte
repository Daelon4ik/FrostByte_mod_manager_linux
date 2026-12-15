<script lang="ts">
  import type { Tone } from "./launcher";
  import type { ApplyProgress, GameInfo } from "./types";
  import CameraToolkit from "./CameraToolkit.svelte";
  import UnresolvedList from "./UnresolvedList.svelte";
  import { plural } from "./util";

  export let game: GameInfo;
  export let logoUrl: string | null;
  export let badge: { tone: Tone; label: string };
  export let summary: { enabled: number; total: number; assets: number } | null;
  export let supported: boolean;
  export let running: boolean;
  export let locked: boolean;
  export let play: { label: string; disabled: boolean; progress: ApplyProgress | null };
  export let blockText: string | null;
  export let message: string | null;
  export let error: string | null;
  export let unresolved: string[];
  export let onPlay: () => void;
  export let onDismiss: () => void;

  $: pct = play.progress && play.progress.total > 0 ? (100 * play.progress.current) / play.progress.total : null;
  const badgeIcon: Record<Tone, string> = { ok: "✓", warn: "!", muted: "—" };
</script>

<aside class="side">
  <div class="body"></div>
  <div class="seam"></div>

  <div class="content">
    {#if logoUrl}
      <img class="logo" src={logoUrl} alt={game.name} draggable="false" />
    {:else}
      <h1 class="name">{game.name}</h1>
    {/if}

    {#if supported}
      <div class="profile"><slot name="profile" /></div>
    {/if}

    {#if !supported}
      <p class="unsupported">Установка модов для этой игры пока не поддерживается.</p>
    {:else if summary}
      <div class="stats">
        <div class="stat pink">
          <b>{summary.enabled} / {summary.total}</b>
          <span>{plural(summary.total, "мод", "мода", "модов")} включено</span>
        </div>
        <div class="stat cyan">
          <b>{summary.assets}</b>
          <span>{plural(summary.assets, "ассет меняют", "ассета меняют", "ассетов меняют")}</span>
        </div>
        <div class="stat tone-{badge.tone}">
          <b>{badgeIcon[badge.tone]}</b>
          <span>{badge.label}</span>
        </div>
      </div>
    {/if}

    <div class="buttons">
      <button
        class="skew primary play"
        class:busy={play.progress !== null}
        style={pct !== null ? `--p: ${pct}%` : undefined}
        disabled={play.disabled}
        on:click={onPlay}
      >
        <span>{play.label}</span>
      </button>
      <slot name="more" />
    </div>

    {#if game.app_id === "1222680"}
      <CameraToolkit {running} disabled={locked} />
    {/if}

    {#if play.progress?.detail}
      <p class="mono detail" title={play.progress.detail}>{play.progress.detail}</p>
    {/if}
    {#if blockText}
      <p class="block">{blockText}</p>
    {/if}
    {#if message || error}
      <div class="note" class:is-error={!!error}>
        <p>{error ?? message}</p>
        <button class="x" title="Скрыть" on:click={onDismiss}>✕</button>
      </div>
    {/if}
    <UnresolvedList items={unresolved} />

    <p class="mono path" title={game.install_dir}>{game.install_dir}</p>
  </div>
</aside>

<style>
  .side {
    position: absolute;
    inset: 0 auto 0 0;
    width: 46%;
    z-index: 4;
  }
  .body,
  .seam {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .body {
    background: var(--panel);
    clip-path: polygon(0 0, 100% 0, 88% 100%, 0 100%);
  }
  /* Thin pink→cyan stripe along the slanted edge. */
  .seam {
    background: linear-gradient(180deg, var(--pink), var(--cyan));
    clip-path: polygon(99.3% 0, 100% 0, 88.7% 100%, 88% 100%);
  }
  .content {
    position: relative;
    height: 100%;
    width: 86%;
    padding: 1.6rem 1.8rem 1rem;
    display: flex;
    flex-direction: column;
    gap: 0.9rem;
    overflow-y: auto;
  }
  .logo {
    align-self: flex-start;
    max-height: 120px;
    max-width: 75%;
    margin-left: -6px;
    object-fit: contain;
  }
  :global([data-theme="light"]) .logo {
    filter: drop-shadow(0 0 1px rgba(0, 0, 0, 0.9)) drop-shadow(0 2px 6px rgba(0, 0, 0, 0.55));
  }
  .name {
    font-size: 2.2rem;
    font-weight: 800;
    font-style: italic;
    line-height: 1.05;
  }
  .unsupported {
    margin: 0;
    padding: 0.7rem 0.9rem;
    border-left: 3px solid var(--warn);
    background: var(--row);
    color: var(--fg-muted);
  }
  .stats {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 0.5rem;
  }
  .stat {
    padding: 0.6rem 0.7rem;
    border-radius: 3px;
    border-left: 3px solid var(--border);
    background: var(--row);
    min-width: 0;
  }
  .stat b {
    display: block;
    font-family: var(--font-display);
    font-size: 1.35rem;
    font-weight: 800;
  }
  .stat span {
    font-size: 0.78rem;
    color: var(--fg-muted);
  }
  .stat.pink {
    border-left-color: var(--pink);
  }
  .stat.cyan {
    border-left-color: var(--cyan);
  }
  .stat.tone-ok {
    border-left-color: var(--ok);
  }
  .stat.tone-ok b {
    color: var(--ok);
  }
  .stat.tone-warn {
    border-left-color: var(--warn);
  }
  .stat.tone-warn b {
    color: var(--warn);
  }
  .buttons {
    display: flex;
    gap: 0.6rem;
    margin-top: 0.3rem;
  }
  .play {
    flex: 1;
    padding: 0.95rem 1rem;
    font-size: 1.15rem;
    letter-spacing: 0.12em;
    min-width: 0;
  }
  .play > span {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .play.busy {
    background: linear-gradient(90deg, var(--pink) var(--p, 0%), rgba(255, 46, 136, 0.45) var(--p, 0%));
    opacity: 1;
  }
  .detail {
    margin: -0.4rem 0 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .block {
    margin: 0;
    color: var(--warn);
    font-size: 0.9em;
  }
  .note {
    display: flex;
    gap: 0.5rem;
    align-items: flex-start;
    padding: 0.5rem 0.7rem;
    border-left: 3px solid var(--ok);
    background: var(--row);
  }
  .note.is-error {
    border-left-color: var(--danger);
  }
  .note p {
    margin: 0;
    flex: 1;
    white-space: pre-wrap;
    color: var(--ok);
  }
  .note.is-error p {
    color: var(--danger);
  }
  .x {
    border: 0;
    background: transparent;
    color: var(--fg-muted);
  }
  .path {
    margin: auto 0 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
