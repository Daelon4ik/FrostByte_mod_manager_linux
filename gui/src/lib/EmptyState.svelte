<script lang="ts">
  export let title: string;
  export let detail: string | null = null;
  export let busy = false;
  export let onRetry: () => void;
</script>

<div class="empty livery">
  <div class="box">
    <h1>{title}</h1>
    {#if detail}<p>{detail}</p>{/if}
    <button class="skew primary" disabled={busy} on:click={onRetry}>
      <span>{busy ? "Ищу игры…" : "Обновить"}</span>
    </button>
  </div>
</div>

<style>
  .empty {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .box {
    max-width: 32rem;
    padding: 2rem 2.5rem;
    border-radius: 6px;
    background: rgba(11, 9, 16, 0.92);
    text-align: center;
  }
  h1 {
    font-size: 1.8rem;
    font-weight: 800;
    font-style: italic;
    margin-bottom: 0.6rem;
  }
  p {
    margin: 0 0 1.4rem;
    color: rgba(255, 255, 255, 0.7);
    white-space: pre-wrap;
  }
</style>
