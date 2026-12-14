# Редизайн GUI «Ночной город» — план реализации

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** заменить три экрана GUI (игры → игра → профиль) одним главным экраном-лаунчером: арт игры на фоне, широкая боковая панель с «Играть», список модов на всю высоту по кнопке в правом верхнем углу, тема «Ночной город» в тёмном и светлом режиме.

**Architecture:** бэкенд получает две команды Tauri: `game_art` (картинки из кэша Steam через asset protocol) и `set_mod_position` (перестановка для перетаскивания). Их логика лежит в `modmgr-core` и покрыта тестами. Фронтенд переписывается вручную, без UI-библиотек. Решения, которые можно проверить без окна (статус слоя, сводка, режим «Играть», причины блокировки, настройки в `localStorage`), вынесены в чистые TS-модули с тестами на vitest. Svelte-компоненты только отображают.

**Tech Stack:** Rust (modmgr-core, Tauri 2.11), Svelte 5.56 (синтаксис `export let`/`$:`, как в проекте), TypeScript, Vite 8, vitest, `@fontsource/exo-2`.

**Spec:** `docs/superpowers/specs/2026-12-14-launcher-redesign-design.md`. Утверждённый макет — `final-v6.html` в `.superpowers/brainstorm/*/content/`. Папки нет в git, она есть только у автора. Если её нет, всё нужное описано в спеке и ниже.

## Global Constraints

- Новых UI-библиотек не добавлять. Разрешены только `@fontsource/exo-2` (dependency) и `vitest` (devDependency).
- Картинки EA (обложки, арт, логотипы) не попадают ни в репозиторий, ни в бандл, ни в фикстуры тестов. В тестах только пустые файлы-заглушки.
- Контракт 13 существующих команд Tauri не меняется. Типы IPC — `gui/src/lib/types.ts`.
- Цвета раскраски: база `#140a1f → #2a1236`, розовый `#ff2e88`, голубой `#2ec5ff`. Зелёный для «ок» и жёлтый для предупреждений — на усмотрение исполнителя, но с контрастом в обоих режимах.
- Кнопки скошены: `transform: skewX(-12deg)`, содержимое выпрямлено обратным `skewX(12deg)`.
- Окно по умолчанию 1280×760, минимум 1024×640.
- Asset protocol даёт доступ только к `<steam_root>/appcache/librarycache`, не шире.
- Весь текст интерфейса на русском. Тексты ошибок бэкенда тоже на русском, как сейчас.
- Читаемость не держится только на `backdrop-filter`: в WebKitGTK без GL он может не работать. У панелей непрозрачность фона не ниже 0.9.
- Перед коммитом: `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`, `cd gui && npm run check && npm test`.

## Review Focus

1. Злой или кривой `app_id` в `game_art` (`"../../etc"`, `""`, `"12a"`) не выходит за пределы `librarycache`: возвращаются три `null` без ошибки. Тест в Task 2.
2. Профиль с повторяющимися или дырявыми `order` (TOML правили руками) после `set_mod_position` получает порядок 0..n-1 без потерь. Позиция за пределами списка прижимается к концу. Тесты в Task 1.
3. В `localStorage` сохранены игра или профиль, которых больше нет (игру удалили, профиль стёрли): берётся первая игра или профиль, без ошибки и пустого экрана. Тест в Task 3 (`pickSaved`).
4. В `localStorage` лежит битый JSON или чужие данные: используются настройки по умолчанию, без исключения. Тест в Task 3.
5. Включённый мод, у которого пропал файл или который не читается: «Играть» с модами заблокирована, а под кнопкой написана причина, как в нынешнем `ProfileScreen`. Если включённых модов ноль, «Играть» запускает без модов. Тесты в Task 3 (`blockReason`, `playMode`).

---

## Карта файлов

| Файл | Что делает |
|---|---|
| `crates/core/src/profile.rs` | + `Profile::set_mod_position` |
| `crates/core/src/steam.rs` | + `GameArt`, `library_cache_dir`, `find_game_art` |
| `gui/src-tauri/src/lib.rs` | + команды `set_mod_position`, `game_art`; scope asset protocol в `setup` |
| `gui/src-tauri/Cargo.toml` | `tauri` feature `protocol-asset` |
| `gui/src-tauri/tauri.conf.json` | размеры окна, `app.security.assetProtocol` |
| `gui/package.json` | `@fontsource/exo-2`, `vitest`, скрипт `test` |
| `gui/src/lib/types.ts` | + `GameArt`; − `Route` |
| `gui/src/lib/prefs.ts` (+`.test.ts`) | настройки в `localStorage`, тема, `pickSaved` |
| `gui/src/lib/launcher.ts` (+`.test.ts`) | `layerBadge`, `profileSummary`, `playMode`, `blockReason` |
| `gui/src/app.css` | переписать: токены темы для двух режимов, раскраска `.livery`, косые кнопки, шрифт |
| `gui/src/App.svelte` | переписать: загрузка игр, выбор игры, тема, пустые состояния |
| `gui/src/lib/TopBar.svelte` | верхняя полоса: название, «МОДЫ N», ☾/☀, ⚙ |
| `gui/src/lib/Launcher.svelte` | главный экран одной игры: держит состояние (профили, view, status, apply/launch) |
| `gui/src/lib/SidePanel.svelte` | логотип, профиль, плашки, «Играть», «⋯», сообщения, путь |
| `gui/src/lib/ProfilePicker.svelte` | выпадающий список профилей + «＋ Новый профиль», форма создания |
| `gui/src/lib/MoreMenu.svelte` | меню «⋯» |
| `gui/src/lib/ModsPanel.svelte` | список модов на всю высоту |
| `gui/src/lib/CoverStrip.svelte` | лента обложек |
| `gui/src/lib/EmptyState.svelte` | Steam не найден / игр нет |
| удалить | `Home.svelte`, `GameScreen.svelte`, `ProfileScreen.svelte`, `Breadcrumb.svelte` |

---

### Task 1: `set_mod_position` в ядре и команда Tauri

**Files:**
- Modify: `crates/core/src/profile.rs` (метод в `impl Profile`, тесты в `mod tests`)
- Modify: `gui/src-tauri/src/lib.rs` (команда рядом с `move_mod`, регистрация в `generate_handler!`)

**Interfaces:**
- Produces: `impl Profile { pub fn set_mod_position(&mut self, mod_index: usize, position: usize) }`. Позиция — место в порядке загрузки, считая с 0. Индексы в массиве `mods` не меняются, меняются только `order`.
- Produces (IPC): `invoke<ProfileView>("set_mod_position", { path, modIndex, position })`.

- [ ] **Step 1: Тесты в `profile.rs`.** Хелпер `fn profile_with_orders(orders: &[u32]) -> Profile` создаёт моды с `id` `"m0".."mN"` и заданными `order`. Хелпер `fn ids_in_order(p: &Profile) -> Vec<&str>` возвращает id, отсортированные по `order`.

```rust
#[test]
fn set_mod_position_moves_down_and_up() {
    let mut p = profile_with_orders(&[0, 1, 2, 3]);
    p.set_mod_position(0, 2);
    assert_eq!(ids_in_order(&p), ["m1", "m2", "m0", "m3"]);
    p.set_mod_position(3, 0);
    assert_eq!(ids_in_order(&p), ["m3", "m1", "m2", "m0"]);
}

#[test]
fn set_mod_position_normalizes_duplicate_and_gapped_orders() {
    let mut p = profile_with_orders(&[5, 5, 9, 2]); // m3, m0, m1, m2 (stable for ties)
    p.set_mod_position(2, 0);
    let mut orders: Vec<u32> = p.mods.iter().map(|m| m.order).collect();
    orders.sort();
    assert_eq!(orders, [0, 1, 2, 3]);
    assert_eq!(ids_in_order(&p), ["m2", "m3", "m0", "m1"]);
}

#[test]
fn set_mod_position_clamps_past_end() {
    let mut p = profile_with_orders(&[0, 1, 2]);
    p.set_mod_position(0, 99);
    assert_eq!(ids_in_order(&p), ["m1", "m2", "m0"]);
}
```

- [ ] **Step 2:** `cargo test -p modmgr-core set_mod_position`. Ожидается ошибка компиляции: метода нет.
- [ ] **Step 3: Реализовать `set_mod_position`.** Отсортировать индексы по `order` стабильной сортировкой (`sort_by_key`), убрать `mod_index`, вставить его на `position.min(len - 1)`, раздать `order = rank`. Предусловие `mod_index < len` проверяет вызывающий код (`check_index` в lib.rs). В методе стоит `debug_assert!`.
- [ ] **Step 4:** `cargo test -p modmgr-core`. Ожидается PASS.
- [ ] **Step 5: Команда в `lib.rs`.** `#[tauri::command(async)] fn set_mod_position(cache: tauri::State<'_, ModInfoCache>, path: String, mod_index: usize, position: usize) -> CmdResult<ProfileView>` через `edit_profile` + `check_index`, как `move_mod`. Добавить в `generate_handler!`.
- [ ] **Step 6:** `cargo build -p app && cargo clippy --workspace -- -D warnings`. Ожидается без ошибок и предупреждений. Имя пакета взять из `gui/src-tauri/Cargo.toml`, `[package] name`.
- [ ] **Step 7: Commit** `core, gui: set_mod_position for drag reordering`.

### Task 2: картинки игры из кэша Steam

**Files:**
- Modify: `crates/core/src/steam.rs` (+ тесты)
- Modify: `gui/src-tauri/src/lib.rs`, `gui/src-tauri/Cargo.toml`, `gui/src-tauri/tauri.conf.json`
- Modify: `gui/src/lib/types.ts`

**Interfaces:**
- Produces (core): `#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)] pub struct GameArt { pub cover: Option<PathBuf>, pub hero: Option<PathBuf>, pub logo: Option<PathBuf> }`
- Produces (core): `pub fn library_cache_dir(steam_root: &Path) -> PathBuf` возвращает `steam_root/appcache/librarycache`.
- Produces (core): `pub fn find_game_art(steam_root: &Path, app_id: &str) -> GameArt`.
- Produces (IPC): `invoke<GameArt>("game_art", { appId })`, где TS-тип `GameArt = { cover: string | null; hero: string | null; logo: string | null }` (пути к файлам). Фронтенд превращает их в URL через `convertFileSrc` из `@tauri-apps/api/core`.

- [ ] **Step 1: Тесты в `steam.rs`** на `tempfile::tempdir()`, файлы пустые (`fs::write(p, b"")`).

```rust
#[test]
fn finds_art_in_per_app_layout() {
    // librarycache/1222680/{library_600x900.jpg, library_hero.jpg, logo.png}
    // → all three Some(...) pointing at those files
}

#[test]
fn finds_art_in_flat_layout() {
    // librarycache/1222680_library_600x900.jpg, 1222680_library_hero.jpg, 1222680_logo.png
    // → all three Some(...)
}

#[test]
fn per_app_layout_wins_and_missing_files_are_none() {
    // per-app dir has only library_hero.jpg, flat has 1222680_library_hero.jpg and 1222680_logo.png
    // → hero = per-app file, logo = flat file, cover = None
}

#[test]
fn rejects_non_numeric_app_ids() {
    // for id in ["", "../librarycache", "12a", "1/2"]: find_game_art(root, id) == GameArt::default()
    // (create a file that "../librarycache" + "/library_hero.jpg" would hit, to prove it is not followed)
}
```

- [ ] **Step 2:** `cargo test -p modmgr-core art`. Ожидается ошибка компиляции.
- [ ] **Step 3: Реализовать `find_game_art`.** Если `app_id` пустой или в нём не только ASCII-цифры, вернуть `GameArt::default()`. Для каждого из трёх файлов (`library_600x900.jpg`, `library_hero.jpg`, `logo.png`) сначала проверить `<cache>/<id>/<name>`, потом `<cache>/<id>_<name>`. Брать только существующий обычный файл (`is_file()`).
- [ ] **Step 4:** `cargo test -p modmgr-core`. Ожидается PASS.
- [ ] **Step 5: Asset protocol.** В `Cargo.toml`: `tauri = { version = "2.11.3", features = ["protocol-asset"] }`. В `tauri.conf.json` → `app.security`: `"assetProtocol": { "enable": true, "scope": [] }`. В `setup` в lib.rs: если `steam::default_steam_root()` найден, вызвать `app.asset_protocol_scope().allow_directory(steam::library_cache_dir(&root), true)?`. Там же в `tauri.conf.json` для окна: `"width": 1280, "height": 760, "minWidth": 1024, "minHeight": 640`.
- [ ] **Step 6: Команда** `#[tauri::command(async)] fn game_art(app_id: String) -> modmgr_core::steam::GameArt`. Если Steam не найден, возвращает `GameArt::default()`. Зарегистрировать. В `types.ts` добавить интерфейс `GameArt`.
- [ ] **Step 7:** `cargo clippy --workspace -- -D warnings`, затем `npm run tauri dev`. Временно вызвать из консоли devtools `await window.__TAURI_INTERNALS__.invoke("game_art", {appId: "1222680"})`. Ожидается три пути. Открыть `convertFileSrc(hero)` в `<img>`: картинка видна. Путь вне `librarycache` через тот же протокол не открывается (403/ошибка).
- [ ] **Step 8: Commit** `core, gui: read game art from Steam's library cache`.

### Task 3: чистая логика фронтенда и тесты

**Files:**
- Modify: `gui/package.json` (`"test": "vitest run"`, devDependency `vitest`)
- Create: `gui/src/lib/prefs.ts`, `gui/src/lib/prefs.test.ts`
- Create: `gui/src/lib/launcher.ts`, `gui/src/lib/launcher.test.ts`

**Interfaces:**
- Produces (`prefs.ts`):
  - `type ThemeChoice = "system" | "dark" | "light"`
  - `interface Prefs { theme: ThemeChoice; lastGameId: string | null; lastProfileByGame: Record<string, string> }` (значение — путь профиля)
  - `const DEFAULT_PREFS: Prefs` = `{ theme: "system", lastGameId: null, lastProfileByGame: {} }`
  - `loadPrefs(storage: Pick<Storage, "getItem">): Prefs` — ключ `"modmgr.prefs"`. Битый JSON, не объект или поля не того типа → соответствующее значение по умолчанию.
  - `savePrefs(storage: Pick<Storage, "setItem">, prefs: Prefs): void`
  - `resolveTheme(choice: ThemeChoice, systemDark: boolean): "dark" | "light"`
  - `pickSaved<T>(items: T[], key: (t: T) => string, saved: string | null | undefined): T | null` — элемент с сохранённым ключом, иначе первый, иначе `null`.
- Produces (`launcher.ts`):
  - `type Tone = "ok" | "warn" | "muted"`
  - `layerBadge(view: ProfileView | null, status: GameStatus | null): { tone: Tone; label: string }`
  - `profileSummary(view: ProfileView): { enabled: number; total: number; assets: number }` (assets — сумма `asset_count` включённых)
  - `playMode(view: ProfileView | null, supported: boolean): "with-mods" | "vanilla"`
  - `blockReason(a: { mode: "with-mods" | "vanilla"; running: boolean; view: ProfileView | null }): string | null`

- [ ] **Step 1: Поставить зависимости.** `cd gui && npm i -D vitest && npm i @fontsource/exo-2` (шрифт понадобится в Task 4). Скрипт `"test": "vitest run"`.
- [ ] **Step 2: Тесты `prefs.test.ts`** (фейковое хранилище — объект с `getItem`/`setItem` над `Map`):
  - `loadPrefs` на пустом хранилище → `DEFAULT_PREFS`
  - `loadPrefs` на `"{not json"` → `DEFAULT_PREFS`, без исключения
  - `loadPrefs` на `'{"theme":"neon","lastGameId":5,"lastProfileByGame":[]}'` → `DEFAULT_PREFS`
  - `loadPrefs` на `'{"theme":"light"}'` → `{ ...DEFAULT_PREFS, theme: "light" }`
  - круговой тест `savePrefs` → `loadPrefs` возвращает то же
  - `resolveTheme("system", true) === "dark"`, `resolveTheme("system", false) === "light"`, `resolveTheme("light", true) === "light"`
  - `pickSaved([{id:"a"},{id:"b"}], x => x.id, "b")` → `{id:"b"}`; с `"gone"` → `{id:"a"}`; `pickSaved([], …, "a")` → `null`
- [ ] **Step 3: Тесты `launcher.test.ts`.** Хелперы `mod(partial: Partial<ModView>): ModView` и `view(mods: ModView[], fingerprint = "fp", path = "/p.toml"): ProfileView`.
  - `layerBadge(v, status с applied.fingerprint === "fp")` → `{ tone: "ok", label: "моды применены" }`
  - `applied.profile_path === v.path`, другой fingerprint → `{ tone: "warn", label: "изменён после применения" }`
  - `foreign_layer: true` → `{ tone: "warn", label: "чужой мод-слой" }`
  - `status === null` или `applied === null` → `{ tone: "muted", label: "не применены" }`
  - `profileSummary`: моды `{enabled:true, asset_count:14}`, `{enabled:true, asset_count:6}`, `{enabled:false, asset_count:9}` → `{ enabled: 2, total: 3, assets: 20 }`
  - `playMode(v с одним включённым, true) === "with-mods"`; `playMode(v без включённых, true) === "vanilla"`; `playMode(v, false) === "vanilla"`; `playMode(null, true) === "vanilla"`
  - `blockReason({ mode: "vanilla", running: true, … }) === "Игра запущена."`
  - `blockReason({ mode: "with-mods", running: false, view с включённым {file_exists:false, name:"X"} })` начинается с `"Не найдены файлы включённых модов: X"`
  - включённый `{file_exists:true, parse_error:"bad", name:"Y"}` → начинается с `"Не читаются включённые моды: Y"`
  - всё в порядке → `null`
- [ ] **Step 4:** `npm test`. Ожидается FAIL: модулей нет.
- [ ] **Step 5: Реализовать `prefs.ts` и `launcher.ts`.** Тексты `blockReason` для модов взять дословно из нынешнего `ProfileScreen.svelte` (`$: blockReason`), а «Установка модов… не поддерживается» туда не переносить: неподдерживаемые игры теперь запускаются в режиме `vanilla`.
- [ ] **Step 6:** `npm test && npm run check`. Ожидается PASS.
- [ ] **Step 7: Commit** `gui: pure launcher logic and prefs, with tests`.

### Task 4: тема, каркас приложения, верхняя полоса, пустые состояния

**Files:**
- Rewrite: `gui/src/app.css`
- Modify: `gui/src/main.ts` (импорт шрифта: `@fontsource/exo-2/600.css`, `700.css`, `800.css`, `800-italic.css`)
- Rewrite: `gui/src/App.svelte`
- Create: `gui/src/lib/TopBar.svelte`, `gui/src/lib/EmptyState.svelte`
- Modify: `gui/src/lib/types.ts` (удалить `Route`)

**Interfaces:**
- Consumes: `loadPrefs`, `savePrefs`, `resolveTheme`, `pickSaved` (Task 3), `GameArt` (Task 2).
- Produces (CSS): тема включается атрибутом `document.documentElement.dataset.theme = "dark" | "light"`. Переменные в обоих режимах: `--bg`, `--panel` (rgba, непрозрачность ≥ 0.9), `--fg`, `--fg-muted`, `--border`, `--pink: #ff2e88`, `--cyan: #2ec5ff`, `--ok`, `--warn`, `--danger`, `--font-display: "Exo 2", sans-serif`. Классы: `.livery` (раскраска: база + две косые полосы 118° + штриховка, как в спеке), `.skew` (косая кнопка, внутренний `<span>` выпрямлен), `.skew.primary` (розовая), `.skew.secondary` (голубая рамка), `.skew.on` (залитая голубая).
- Produces (`TopBar.svelte`): props `modsCount: number | null` (`null` — кнопка неактивна), `modsOpen: boolean`, `modsDisabledReason: string | null`, `theme: "dark" | "light"`, `onToggleMods(): void`, `onToggleTheme(): void`, `onRefreshGames(): void`. Слева название из `productName` («EA Mod Manager»). ⚙ открывает меню с одним пунктом «Обновить список игр».
- Produces (`EmptyState.svelte`): props `title: string`, `detail: string | null`, `onRetry(): void`. Фон `.livery` на всё окно.
- Produces (`App.svelte`): держит `games: GameInfo[]`, `selected: GameInfo | null` (через `pickSaved` по `prefs.lastGameId`), `modsOpen`, тему. Рендерит `TopBar`, затем `EmptyState` или `<Launcher game={selected} games={games} …>` (Task 5). Пока Task 5 не сделана, вместо `Launcher` можно временно вывести название игры.

- [ ] **Step 1:** Переписать `app.css` по контракту выше. Режим `system` следит за `matchMedia("(prefers-color-scheme: dark)")` и перерисовывается при смене системной темы.
- [ ] **Step 2:** `TopBar`, `EmptyState`, `App.svelte`. Тексты пустых состояний: ошибка `list_games` → «Steam не найден» + текст ошибки; пустой список → «Frostbite-игры не найдены»; кнопка «Обновить».
- [ ] **Step 3:** `npm run check && npm test`. Ожидается чисто.
- [ ] **Step 4: Ручная проверка** в `npm run tauri dev`. Полоса раскрашена, шрифт Exo 2 (кириллица не падает в запасной шрифт), ☾/☀ переключает режим и запоминает его после перезапуска. Если временно переименовать папку Steam, видно «Steam не найден».
- [ ] **Step 5: Commit** `gui: Night City theme, app shell and top bar`.

### Task 5: главный экран — фон, боковая панель, лента обложек, «Играть»

**Files:**
- Create: `gui/src/lib/Launcher.svelte`, `gui/src/lib/SidePanel.svelte`, `gui/src/lib/CoverStrip.svelte`
- Modify: `gui/src/App.svelte` (подключить `Launcher`)

**Interfaces:**
- Consumes: `layerBadge`, `profileSummary`, `playMode`, `blockReason` (Task 3); `statusPoller`, `errText`, `plural` (`util.ts`); `UnresolvedList.svelte`; команды `list_profiles`, `load_profile_view`, `game_status`, `apply_profile` (+ событие `apply-progress`), `launch_game`, `game_art`.
- Produces (`Launcher.svelte`): props `game: GameInfo`, `games: GameInfo[]`, `art: Record<string, GameArt>` (кэш по `app_id`, его заполняет `App`), `modsOpen: boolean`, `onSelectGame(g: GameInfo): void`, `onBusyChange(busy: boolean): void`, `onModsInfo(info: { count: number | null; disabledReason: string | null }): void` (для `TopBar`). Держит `profiles`, `profile` (через `pickSaved` по `prefs.lastProfileByGame[game.app_id]`), `view`, `status`, `applying`, `progress`, `message`, `error`, `lastApplied`. Перезагружает всё при смене `game`.
- Produces (`SidePanel.svelte`): чистое отображение. Props: `game`, `logoUrl: string | null`, `badge`, `summary | null`, `supported: boolean`, `play: { label: string; disabled: boolean; progress: ApplyProgress | null }`, `blockText: string | null`, `message: string | null`, `error: string | null`, `unresolved: string[]`, слоты или колбэки для профиля и «⋯» (заполняются в Task 6), `onPlay(): void`, `onDismiss(): void`.
- Produces (`CoverStrip.svelte`): props `games`, `selectedId`, `coverUrl: (g: GameInfo) => string | null`, `hidden: boolean`, `onSelect(g)`.

- [ ] **Step 1: `Launcher.svelte`.** Логика переносится из `ProfileScreen.svelte`: `apply()` с подтверждением чужого слоя, подписка на `apply-progress`, `launchWithMods()`. Из `GameScreen.svelte` переносится `launchVanilla`. «Играть» вызывает `playMode(view, supported)`: `with-mods` → apply(false) + `launch_game(withMods: true)`, `vanilla` → `launch_game(withMods: false)`. Надписи на кнопке: обычная «▶ ИГРАТЬ», во время применения — `progress.stage` и заливка по `current/total`, при `status.running` — «ИГРА ЗАПУЩЕНА» (неактивна). Пока идёт применение или запуск, `onBusyChange(true)`: `App` блокирует ленту обложек, кнопку «МОДЫ» и ⚙, а `Launcher` блокирует выбор профиля и «⋯». Это аналог нынешнего `locked`.
- [ ] **Step 2: Раскладка.** Фон — `hero` через `convertFileSrc`, а если его нет, `.livery`. Затемнение снизу в тёмном режиме, высветление в светлом. `SidePanel` шириной около 46% с косым срезом (`clip-path: polygon(0 0,100% 0,88% 100%,0 100%)`) и розово-голубым швом по срезу. Внутри сверху вниз: логотип (или название игры шрифтом `--font-display`), место под профиль, три плашки (`N / M` «модов включено», `K` «ассетов меняют», значок и текст `badge`), строка «Играть» + «⋯», строка `blockText`, сообщения и ошибки с ✕, путь к игре моноширинным внизу. Для неподдерживаемой игры вместо плашек строка «Установка модов для этой игры пока не поддерживается».
- [ ] **Step 3: `CoverStrip`** в правом нижнем углу. Выбранная обложка 84×126 с розовой обводкой, остальные 64×96 с непрозрачностью 0.65. Если обложки нет, плашка `.livery` с названием игры. Горизонтальная прокрутка, если не помещается. Выбранная игра сохраняется в `prefs.lastGameId`.
- [ ] **Step 4:** `npm run check && npm test`. Ожидается чисто.
- [ ] **Step 5: Ручная проверка** на NFS Heat и Payback. Переключение игр меняет арт, логотип и плашки. «Играть» на Heat применяет моды с прогрессом и запускает, на Payback запускает без модов. Пока игра запущена, кнопка «ИГРА ЗАПУЩЕНА». Опрос статуса раз в 3 с не вызывает мигания. Окно 1024×640: ничего не обрезано и не наезжает.
- [ ] **Step 6: Commit** `gui: launcher main screen with side panel and cover strip`.

### Task 6: выбор профиля и меню «⋯»

**Files:**
- Create: `gui/src/lib/ProfilePicker.svelte`, `gui/src/lib/MoreMenu.svelte`
- Modify: `gui/src/lib/Launcher.svelte`, `gui/src/lib/SidePanel.svelte`

**Interfaces:**
- Consumes: команды `list_profiles`, `create_profile`, `delete_profile`, `remove_mod_layer`, `apply_profile` (force), `launch_game`; `ask` из `@tauri-apps/plugin-dialog`.
- Produces (`ProfilePicker.svelte`): props `profiles: ProfileSummary[]`, `current: ProfileSummary | null`, `disabled: boolean`, `onSelect(p)`, `onCreate(name: string): Promise<void>`. Выпадающий список на всю ширину панели, последний пункт «＋ Новый профиль» открывает поле имени и кнопку «Создать». Если `profiles` пуст, поле и «Создать» показываются сразу, вместо списка.
- Produces (`MoreMenu.svelte`): props `supported: boolean`, `hasProfile: boolean`, `layerPresent: boolean`, `disabled: boolean`, колбэки `onPlayVanilla`, `onReapply`, `onNewProfile`, `onDeleteProfile`, `onRemoveLayer`. Пункты по порядку: «▶ Играть без модов», «↻ Переприменить моды», разделитель, «＋ Новый профиль», «Удалить профиль» (красный), разделитель, «Убрать моды из игры» (красный). Для неподдерживаемой игры видна только «Играть без модов». Закрывается кликом мимо и по Esc.

- [ ] **Step 1:** Реализовать оба компонента. В `Launcher` перенести `createProfile`, `deleteProfile`, `removeLayer` с текстами подтверждений дословно из `GameScreen.svelte`. Выбор профиля сохраняется в `prefs.lastProfileByGame[game.app_id]`. После удаления текущего профиля выбирается первый оставшийся.
- [ ] **Step 2:** Если у игры нет профилей, плашки заменяются формой создания (ProfilePicker в этом режиме), «Играть» работает в режиме `vanilla`.
- [ ] **Step 3:** `npm run check && npm test`. Ожидается чисто.
- [ ] **Step 4: Ручная проверка.** Создать профиль, переключиться, удалить (с подтверждением), убрать мод-слой (с подтверждением, статус становится «не применены»), «Переприменить» показывает прогресс. На Payback в меню только «Играть без модов». Перезапуск приложения возвращает последнюю игру и профиль. Удалённый снаружи профиль не ломает старт.
- [ ] **Step 5: Commit** `gui: profile picker and more-actions menu`.

### Task 7: список модов на всю высоту

**Files:**
- Create: `gui/src/lib/ModsPanel.svelte`
- Modify: `gui/src/lib/Launcher.svelte`, `gui/src/App.svelte` (кнопка «МОДЫ» в `TopBar` ↔ `modsOpen`)

**Interfaces:**
- Consumes: команды `set_mod_enabled`, `remove_mod_from_profile`, `add_mods_to_profile`, `set_mod_position` (Task 1), `move_mod`; `open` из `@tauri-apps/plugin-dialog` (фильтр `fbmod`, как сейчас); `plural`.
- Produces (`ModsPanel.svelte`): props `view: ProfileView`, `locked: boolean`, `onClose()`, `onToggle(index: number, enabled: boolean)`, `onRemove(index: number)`, `onAdd()`, `onMoveTo(index: number, position: number)`, `onStep(index: number, direction: -1 | 1)`.

- [ ] **Step 1: Раскладка.** Панель от низа верхней полосы до низа окна, левый край на 41% ширины окна с косым срезом и тенью. Шапка `.livery`: «МОДЫ · <профиль>», справа «ниже — приоритетнее» и ✕. Строка мода: ручка ⋮⋮, галочка, название (`name ?? id`), версия, `N ассет(а/ов)` через `plural`, ✕. Под строкой мелко `category · description`. Текстом в строке: «пересекается с: …», «N ассетов перекрыто модами ниже», «файл не найден», «не удалось прочитать: …» (формулировки из нынешнего `ProfileScreen`). Внизу закреплена «＋ Добавить .fbmod». Пустой профиль: «В профиле нет модов — добавьте файлы .fbmod.». Список прокручивается внутри.
- [ ] **Step 2: Перетаскивание на pointer-событиях** (не HTML5 DnD). Ручка захватывает указатель (`setPointerCapture`). Позиция считается по середине строк, во время перетаскивания видна линия вставки. При отпускании вызывается `onMoveTo(index, position)`, если позиция изменилась. Клавиатура: Alt+↑/↓ на строке в фокусе вызывает `onStep`. Пока `locked`, всё неактивно.
- [ ] **Step 3: Связка.** «МОДЫ» в `TopBar` переключает `modsOpen`. Пока панель открыта, кнопка `.skew.on`, а `CoverStrip` скрыт. Для неподдерживаемой игры или без профиля кнопка неактивна, причина в `title`. Число на кнопке — `profileSummary(view).enabled`. Esc закрывает панель.
- [ ] **Step 4:** `npm run check && npm test`. Ожидается чисто.
- [ ] **Step 5: Ручная проверка** на профиле с 3+ модами. Включение и выключение обновляет число на кнопке и плашки. Перетаскивание первого мода в конец сохраняется после перезапуска. Alt+↓ двигает мод. Удаление и добавление `.fbmod` работают. Предупреждения о пересечениях видны. Длинный список (10+ модов, можно добавить один файл в несколько профилей или сделать копии) прокручивается.
- [ ] **Step 6: Commit** `gui: full-height mods panel with drag reordering`.

### Task 8: уборка и документация

**Files:**
- Delete: `gui/src/lib/Home.svelte`, `GameScreen.svelte`, `ProfileScreen.svelte`, `Breadcrumb.svelte`
- Modify: `README.md` (раздел про GUI: один экран-лаунчер, тема, картинки из кэша Steam), `docs/ARCHITECTURE.md` (если там описаны экраны GUI)

- [ ] **Step 1:** Удалить старые компоненты. `grep -rn "Home\|GameScreen\|ProfileScreen\|Breadcrumb" gui/src` должен вернуть пусто.
- [ ] **Step 2:** Обновить README/ARCHITECTURE: что показывает GUI и откуда берутся картинки (только локальный кэш Steam, ничего не скачивается и не хранится в репо).
- [ ] **Step 3: Полная проверка.** `cargo test --workspace && cargo clippy --workspace -- -D warnings && cd gui && npm run check && npm test && npm run tauri build` — всё зелёное, AppImage собирается. `git ls-files | grep -iE '\.(jpg|png)$'` не показывает новых картинок, кроме иконок приложения.
- [ ] **Step 4: Commit** `gui: drop old screens, document the launcher UI`.
