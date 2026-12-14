<script lang="ts">
  import { onDestroy } from "svelte";
  import { displayName } from "./launcher";
  import type { ModView, ProfileView } from "./types";
  import { plural } from "./util";

  export let view: ProfileView;
  export let locked = false;
  export let onClose: () => void;
  export let onToggle: (index: number, enabled: boolean) => void;
  export let onRemove: (index: number) => void;
  export let onAdd: () => void;
  /** Drop: put mod `index` at load-order `position` (0 = loads first). */
  export let onMoveTo: (index: number, position: number) => void;
  /** Alt+↑/↓: one step earlier (-1) or later (1). */
  export let onStep: (index: number, direction: -1 | 1) => void;

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape" && drag === null) onClose();
  };
  window.addEventListener("keydown", onKey);
  onDestroy(() => window.removeEventListener("keydown", onKey));

  // ---- drag-and-drop on pointer events (HTML5 DnD is unreliable in WebKitGTK)
  let list: HTMLElement;
  /** Dragged mod's `index` and its row position when the drag started. */
  let drag: { index: number; from: number } | null = null;
  /** Gap the mod would drop into: 0 = before the first row, n = after the last. */
  let slot: number | null = null;

  function startDrag(e: PointerEvent, m: ModView, pos: number) {
    if (locked || e.button !== 0) return;
    try {
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    } catch {
      // Pointer already gone; the drag still works while it stays on the grip.
    }
    drag = { index: m.index, from: pos };
    slot = pos;
    e.preventDefault();
  }

  function moveDrag(e: PointerEvent) {
    if (!drag) return;
    const rows = Array.from(list.querySelectorAll<HTMLElement>("[data-row]"));
    slot = rows.filter((r) => {
      const b = r.getBoundingClientRect();
      return b.top + b.height / 2 < e.clientY;
    }).length;
    // Scroll the list when dragging near its edges.
    const box = list.getBoundingClientRect();
    if (e.clientY < box.top + 30) list.scrollTop -= 12;
    else if (e.clientY > box.bottom - 30) list.scrollTop += 12;
  }

  function endDrag() {
    if (drag && slot !== null) {
      const position = slot > drag.from ? slot - 1 : slot;
      if (position !== drag.from) onMoveTo(drag.index, position);
    }
    drag = null;
    slot = null;
  }

  /** The line shows only where a drop would actually move the mod. */
  $: lineAt = drag && slot !== null && slot !== drag.from && slot !== drag.from + 1 ? slot : null;

  function onRowKey(e: KeyboardEvent, m: ModView) {
    if (!e.altKey || locked) return;
    if (e.key === "ArrowUp") {
      e.preventDefault();
      onStep(m.index, -1);
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      onStep(m.index, 1);
    }
  }
</script>

<section class="mods" aria-label="Моды">
  <div class="seam"></div>
  <header class="head livery">
    <h2>Моды · {view.name}</h2>
    <span class="hint">ниже — приоритетнее</span>
    <button class="close" title="Закрыть (Esc)" on:click={onClose}>✕</button>
  </header>

  <div class="list" role="list" bind:this={list} class:dragging={drag !== null}>
    {#if view.mods.length === 0}
      <p class="empty">В профиле нет модов — добавьте файлы .fbmod.</p>
    {/if}
    {#each view.mods as m, pos (m.index)}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
      <div
        class="row"
        role="listitem"
        aria-label={displayName(m)}
        class:off={!m.enabled}
        class:dragged={drag?.index === m.index}
        class:line-before={lineAt === pos}
        class:line-after={lineAt === view.mods.length && pos === view.mods.length - 1}
        data-row
        tabindex="0"
        title="Alt+↑ / Alt+↓ — изменить порядок"
        on:keydown={(e) => onRowKey(e, m)}
      >
        <div class="line">
          <span
            class="grip"
            title="Перетащите, чтобы изменить порядок"
            role="button"
            tabindex="-1"
            on:pointerdown={(e) => startDrag(e, m, pos)}
            on:pointermove={moveDrag}
            on:pointerup={endDrag}
            on:pointercancel={endDrag}>⋮⋮</span
          >
          <input
            type="checkbox"
            checked={m.enabled}
            disabled={locked}
            title={m.enabled ? "Выключить" : "Включить"}
            on:change={(e) => onToggle(m.index, e.currentTarget.checked)}
          />
          <b class="name">{displayName(m)}</b>
          {#if m.version}<span class="muted">v{m.version}</span>{/if}
          <span class="assets muted">
            {#if m.file_exists && !m.parse_error}
              {m.asset_count} {plural(m.asset_count, "ассет", "ассета", "ассетов")}
            {:else}—{/if}
          </span>
          <button class="remove" title="Убрать из профиля" disabled={locked} on:click={() => onRemove(m.index)}
            >✕</button
          >
        </div>
        {#if m.category || m.description}
          <p class="meta" title={m.description ?? ""}>
            {[m.category, m.description].filter(Boolean).join(" · ")}
          </p>
        {/if}
        {#if !m.file_exists}
          <p class="warn danger">файл не найден: <span class="mono">{m.source}</span></p>
        {/if}
        {#if m.parse_error}
          <p class="warn danger">не удалось прочитать: {m.parse_error}</p>
        {/if}
        {#if m.conflicts_with.length > 0}
          <p class="warn">пересекается с: {m.conflicts_with.join(", ")}</p>
        {/if}
        {#if m.overridden_assets > 0}
          <p class="warn">
            {m.overridden_assets}
            {plural(m.overridden_assets, "ассет перекрыт", "ассета перекрыты", "ассетов перекрыто")} модами ниже
          </p>
        {/if}
      </div>
    {/each}
  </div>

  <footer class="foot">
    <button class="skew secondary" disabled={locked} on:click={onAdd}><span>+ Добавить .fbmod</span></button>
  </footer>
</section>

<style>
  .mods {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 41%;
    right: 0;
    z-index: 6;
    display: flex;
    flex-direction: column;
    background: var(--panel);
    clip-path: polygon(4.5% 0, 100% 0, 100% 100%, 0 100%);
  }
  .seam {
    position: absolute;
    inset: 0;
    pointer-events: none;
    z-index: 1;
    background: linear-gradient(180deg, var(--pink), var(--cyan));
    clip-path: polygon(4.5% 0, 5.2% 0, 0.7% 100%, 0 100%);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 0.75rem 0.9rem 0.75rem 7%;
    flex-shrink: 0;
  }
  .head h2 {
    font-size: 1.05rem;
    font-weight: 800;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.6);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .hint {
    margin-left: auto;
    white-space: nowrap;
    font-size: 0.85em;
    text-shadow: 0 1px 2px #000;
  }
  .close {
    border: 0;
    background: transparent;
    color: #fff;
    font-size: 1.1rem;
    text-shadow: 0 1px 2px #000;
  }
  .list {
    flex: 1;
    overflow-y: auto;
    padding: 0.8rem 1rem 0.8rem 6%;
  }
  .list.dragging {
    cursor: grabbing;
    user-select: none;
  }
  .empty {
    color: var(--fg-muted);
  }
  .row {
    position: relative;
    padding: 0.5rem 0.7rem;
    margin-bottom: 0.4rem;
    border-radius: 3px;
    background: var(--row);
  }
  .row:focus-visible {
    outline: 2px solid var(--cyan);
  }
  .row.off .name,
  .row.off .meta {
    opacity: 0.5;
  }
  .row.dragged {
    opacity: 0.45;
  }
  .row.line-before::before,
  .row.line-after::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    height: 3px;
    border-radius: 2px;
    background: var(--cyan);
    box-shadow: 0 0 8px var(--cyan);
  }
  .row.line-before::before {
    top: -4px;
  }
  .row.line-after::after {
    bottom: -4px;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .grip {
    cursor: grab;
    color: var(--fg-muted);
    padding: 0 0.15rem;
    touch-action: none;
    user-select: none;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .assets {
    white-space: nowrap;
    font-size: 0.85em;
  }
  .remove {
    border: 0;
    background: transparent;
    color: var(--fg-muted);
    padding: 0 0.2rem;
  }
  .remove:hover:not(:disabled) {
    color: var(--danger);
  }
  .meta,
  .warn {
    margin: 0.2rem 0 0 2.6rem;
    font-size: 0.82em;
  }
  .meta {
    color: var(--fg-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .warn {
    color: var(--warn);
  }
  .warn.danger {
    color: var(--danger);
  }
  .foot {
    flex-shrink: 0;
    padding: 0.7rem 1rem 0.9rem 4%;
    border-top: 1px solid var(--border);
  }
</style>
