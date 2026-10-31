<script lang="ts">
  import { plural } from "./util";

  /** `AppliedState.content_unresolved`. Renders nothing when empty. */
  export let items: string[];
</script>

{#if items.length > 0}
  <details class="warning">
    <summary>
      {items.length}
      {plural(items.length, "ассет не применён", "ассета не применены", "ассетов не применены")}
      — остались ванильными
    </summary>
    <p class="hint">
      Мод добавляет новый контент или требует ещё не реализованную поддержку —
      для этих ассетов игра использует оригинальные данные.
    </p>
    <ul>
      {#each items as path}
        <li>{path}</li>
      {/each}
    </ul>
  </details>
{/if}

<style>
  .hint {
    margin: 0.3rem 0 0;
    opacity: 0.8;
  }
</style>
