<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";
  import { hotkeys, keyName, readSettings, speeds, toggles, writeSettings, type Settings } from "./cameraToolkit";
  import { errText } from "./util";

  export let running: boolean;
  export let disabled: boolean;

  let dialog: HTMLDialogElement;
  let ini = "";
  let values: Settings = {};
  let busy = false;
  let error = "";
  let note = "";
  let keysOpen = false;
  let binding = "";
  let launched = false;

  $: if (!running) launched = false;

  async function load(pick: boolean) {
    busy = true;
    error = "";
    try {
      const archive = pick ? await open({ filters: [{ name: "Camera Toolkit 2.1.2", extensions: ["rar"] }] }) : null;
      if (pick && !archive) return;
      const text = await invoke<string | null>("load_camera_toolkit", { archive });
      if (text !== null) {
        values = readSettings(text);
        ini = text;
      }
    } catch (e) {
      error = errText(e);
    } finally {
      busy = false;
    }
  }

  function show() {
    ini = "";
    note = "";
    binding = "";
    keysOpen = false;
    dialog.showModal();
    void load(false);
  }

  async function save(launch: boolean) {
    busy = true;
    error = note = "";
    try {
      const updated = writeSettings(ini, values);
      if (updated !== ini) {
        await invoke("save_camera_settings", { original: ini, updated });
        ini = updated;
      }
      if (launch) {
        await invoke("launch_camera_toolkit");
        launched = true;
      } else {
        note = "Настройки сохранены. Изменения вступят в силу при следующем запуске инструмента.";
      }
    } catch (e) {
      error = errText(e);
    } finally {
      busy = false;
    }
  }

  function capture(event: KeyboardEvent, key: string) {
    if (binding !== key || event.key === "Tab") return;
    event.preventDefault();
    if (event.key === "Escape") {
      binding = "";
      return;
    }
    // Camera Toolkit stores Windows virtual-key codes. Prefer the physical
    // letter for non-Latin layouts, then WebKit's legacy Windows key code.
    const code = /^Key[A-Z]$/.test(event.code) ? event.code.charCodeAt(3) : event.keyCode;
    if (code > 0 && code <= 255) {
      values[key] = event.key === "Backspace" ? 0 : code;
      binding = "";
      note = "";
    }
  }
</script>

<button class="camera" {disabled} on:click={show} aria-haspopup="dialog">
  <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true">
    <path d="M3 7h4l2-3h6l2 3h4a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1Z"/>
    <circle cx="12" cy="13" r="4"/>
  </svg>
  Camera Toolkit
  <span>{launched ? "Запуск выполнен" : "v2.1.2"} ›</span>
</button>

<dialog bind:this={dialog} aria-labelledby="camera-title" on:cancel={(e) => { if (busy) e.preventDefault(); }}>
  <header class="livery">
    <h2 id="camera-title">Camera Toolkit <small>2.1.2</small></h2>
    <button aria-label="Закрыть" disabled={busy} on:click={() => dialog.close()}>✕</button>
  </header>

  {#if ini}
    <nav aria-label="Разделы Camera Toolkit">
      <button aria-pressed={!keysOpen} on:click={() => (keysOpen = false)}>Камера</button>
      <button aria-pressed={keysOpen} on:click={() => (keysOpen = true)}>Горячие клавиши</button>
    </nav>
    <fieldset disabled={busy} on:input={() => (note = "")}>
      {#if keysOpen}
        <p class="muted">Нажмите на клавишу и задайте новую. Backspace снимает назначение, Esc отменяет ввод.</p>
        {#each Object.entries(hotkeys) as [key, label]}
          <div class="row">
            {label}
            <button class="key" class:binding={binding === key} aria-label={label}
              on:click={() => (binding = key)} on:blur={() => (binding = "")}
              on:keydown={(e) => capture(e, key)}>
              {binding === key ? "Нажмите…" : keyName(values[key])}
            </button>
          </div>
        {/each}
      {:else}
        {#each Object.entries(toggles) as [key, label]}
          <label class="row">
            {label}
            <input type="checkbox" checked={!!values[key]} on:change={(e) => (values[key] = Number(e.currentTarget.checked))} />
          </label>
        {/each}
        <h3>Скорость и траектория</h3>
        {#each Object.entries(speeds) as [key, label]}
          <label class="row">
            {label}
            <input type="number" step="any" min="0" bind:value={values[key]} />
          </label>
        {/each}
      {/if}
    </fieldset>
  {:else if busy}
    <p>Проверяю файлы Camera Toolkit…</p>
  {:else}
    <p>Выберите исходный RAR-архив Camera Toolkit 2.1.2 для NFS Heat. Лаунчер распакует его в свою папку данных.</p>
  {/if}

  <footer>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {:else if note}
      <p class="ok" role="status">{note}</p>
    {:else if ini}
      <p class="muted" role="status">
        {#if launched}
          Вернитесь в игру. Меню Camera Toolkit — {keyName(values.ToggleUI)}, камера — {keyName(values.ToggleCamera)}.
        {:else if running}
          Дождитесь загрузки игры. При запуске инструмента настройки сохранятся автоматически.
        {:else}
          Сначала запустите NFS Heat, затем вернитесь сюда через Alt+Tab.
        {/if}
      </p>
    {/if}
    <div class="actions">
      {#if ini}
        <button class="skew" disabled={busy} on:click={() => save(false)}><span>Сохранить</span></button>
        <button class="skew primary" disabled={busy || !running || launched} on:click={() => save(true)}>
          <span>{busy ? "Подождите…" : launched ? "Запуск выполнен" : "Запустить"}</span>
        </button>
      {:else if !busy}
        <button class="skew primary" on:click={() => load(true)}><span>Выбрать RAR</span></button>
      {/if}
    </div>
  </footer>
</dialog>

<style>
  .camera, header, .row, nav, .actions {
    display: flex;
    align-items: center;
    gap: 0.8rem;
  }
  .camera {
    background: var(--row);
    border: 0;
    border-left: 3px solid var(--cyan);
    border-radius: 3px;
    padding: 0.75rem;
    font: 700 1rem var(--font-display);
  }
  .camera:hover, .key:hover, nav button:hover { background: var(--row-hover); }
  .camera svg { color: var(--cyan); }
  .camera span { margin-left: auto; font-size: 0.9em; color: var(--fg-muted); }
  dialog {
    width: min(34rem, 94vw);
    max-height: 92vh;
    padding: 0;
    color: var(--fg);
    background: var(--panel-solid);
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  dialog[open] { display: flex; flex-direction: column; }
  dialog::backdrop { background: rgba(5, 3, 10, 0.68); }
  header, .row { justify-content: space-between; }
  header { padding: 0.8rem 1.3rem; }
  small { font-size: 0.7em; }
  header button, nav button {
    background: transparent;
    border: none;
    padding: 0.55rem;
    font-weight: 700;
  }
  nav { padding: 0.4rem 1rem 0; border-bottom: 1px solid var(--border); }
  nav button { border-bottom: 3px solid transparent; }
  nav button[aria-pressed=true] { border-color: var(--cyan); }
  fieldset {
    padding: 0.6rem 1.4rem;
    margin: 0;
    border: 0;
    min-height: 0;
    overflow-y: auto;
  }
  h3 { margin: 0.8rem 0 0.4rem; }
  .row { padding: 0.32rem 0; min-height: 2rem; }
  input[type=checkbox] { width: 1.15rem; height: 1.15rem; accent-color: var(--pink); }
  .key, input[type=number] {
    width: 7rem;
    padding: 0.32rem;
    color: var(--fg);
    font: inherit;
    text-align: center;
    border-radius: 3px;
    border: 1px solid var(--border);
    background: var(--row);
  }
  .binding { outline: 2px solid var(--cyan); }
  footer { padding: 0.8rem 1.4rem 1rem; border-top: 1px solid var(--border); }
  p { margin: 0 0 0.7rem; font-size: 0.93rem; overflow-wrap: anywhere; }
  dialog > p { margin: 1.4rem; }
  .actions { justify-content: flex-end; }
</style>
