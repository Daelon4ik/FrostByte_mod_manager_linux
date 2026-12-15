# EA Mod Manager (рабочее название)

Кроссплатформенный (нативно для Linux) мод-менеджер для игр на движке
**Frostbite** (Battlefield, Mass Effect, Dragon Age, Need for Speed,
FIFA/EA Sports FC и др.) — духовный аналог
[FrostyModManager](https://github.com/CadeEvs/FrostyToolsuite), но
рассчитанный на Linux как основную платформу (запуск игр через Proton/Wine,
EA App через Lutris/Heroic/Bottles), без необходимости в Windows-хосте.

## Зачем

FrostyModManager — де-факто стандарт для моддинга Frostbite-игр, но:

- он написан под .NET/WPF и на Linux работает только через Wine, с
  ограничениями (DLL-инъекция в процесс игры, доступ к реестру Windows,
  пути в стиле Windows);
- нет нормальной интеграции с Linux-лаунчерами игр (Steam Proton prefix,
  Lutris, Heroic Games Launcher для EA App);
- нет CLI/скриптуемости для автоматизации (CI сборки модпаков, батч-установка).

Цель проекта — сделать инструмент, который на Linux работает "из коробки",
без Wine-обвязки вокруг самого менеджера (хотя патчимая игра всё ещё может
идти под Proton).

## Статус проекта

**v0.1.0 — MVP: GUI/CLI без установки модов.** Референсная игра —
**Need for Speed Heat**. Research spike фазы 0 продвинулся далеко (реальный
механизм установки модов у игры найден и понят, формат `.sb`/`.toc`/сжатия
разобран — см. [ROADMAP](docs/ROADMAP.md)), но install-engine (реальное
применение мода к игре) **не реализован**: он упирается не в отсутствие
кода, а в нерешённый реверс формата EBX-дельты внутри `.fbmod` — какие
конкретно байты мод меняет в ассете игры. Это открытая research-задача без
предсказуемого срока, см. [FILE_FORMATS.md](docs/FILE_FORMATS.md).

Что уже работает:
- `modmgr-core::fbmod` — читает реальные `.fbmod` моды (проверено на 7
  файлах NitroPower_*.fbmod): имя, категория, версия, описание, список
  путей ассетов, которые мод патчит.
- `modmgr-core::steam` + `modmgr-core::frostbite_games` — находит
  установленные Steam-игры и фильтрует их по курируемому списку известных
  Frostbite-игр.
- `modmgr-core::profile` — modlist-профиль (список модов + порядок) в TOML.
- `modmgr` (CLI): `modmgr games list [--all]`, `modmgr mod inspect
  <файл.fbmod>`.
- GUI (Tauri + Svelte): игровой лаунчер в теме «Ночной город» (тёмный и
  светлый режим). Один экран на игру: арт игры, боковая панель с профилем,
  сводкой и кнопкой «Играть» (применяет моды и запускает игру через
  Steam), лента обложек для переключения игр. Список модов открывается
  кнопкой «Моды»: включение/выключение, порядок перетаскиванием,
  добавление `.fbmod`, предупреждения о конфликтах. Обложки, арт и логотипы
  берутся только из локального кэша Steam
  (`~/.local/share/Steam/appcache/librarycache`) — ничего не скачивается и
  не хранится в репозитории.

Чего нет: install-engine (см. выше). См. [ROADMAP](docs/ROADMAP.md) для
статуса по пунктам.

### Запуск

Для сборки нужен кросс-компилятор mingw-w64 (из него собирается
встроенный `CryptBase.dll`): Arch — `mingw-w64-gcc`, Debian/Ubuntu —
`gcc-mingw-w64-x86-64`. Во время работы ничего стороннего не нужно.

CLI/core:
```sh
cd ea_mod_manager
cargo build --workspace
cargo test --workspace
cargo run -p modmgr -- games list
cargo run -p modmgr -- mod inspect /путь/к/Mod.fbmod
```

GUI (разработка):
```sh
cd gui
npm install
npm run tauri dev
```

GUI (собрать AppImage):
```sh
cd gui
npm run tauri build
```

### Camera Toolkit 2.1.2 для Need for Speed Heat

1. Откройте **Camera Toolkit** под кнопкой «Играть». Лаунчер ищет
   `122e33-[NFSH]CamToolKitV2.1.2.rar` в папке загрузок. Если архив
   лежит в другом месте, нажмите «Выбрать RAR». Для распаковки нужен
   `unrar`. Поддерживается исходный архив версии 2.1.2 с проверкой SHA-256.
2. Настройте камеру и горячие клавиши. Нажмите «Сохранить» и закройте окно.
3. Запустите Heat через Steam с модами или без них. После загрузки игры
   вернитесь в лаунчер через Alt+Tab и нажмите **Camera Toolkit → Запустить**.
   Лаунчер сохранит настройки и вызовет утилиту через Proton в префиксе Heat.
4. Вернитесь в игру. По умолчанию F1 открывает меню, F2 переключает камеру,
   Caps Lock скрывает интерфейс игры, F5 ставит игру на паузу.

Файлы утилиты и общие для всех профилей настройки хранятся в
`$XDG_DATA_HOME/dev.modmgr.gui/CamToolKitV2` (обычно в `~/.local/share`).
Автор утилиты ARCHIE запрещает её распространение, поэтому для импорта
нужна ваша локальная копия архива.

## Документация

- [VISION.md](docs/VISION.md) — цели, принципы, нецели, целевая аудитория.
- [ARCHITECTURE.md](docs/ARCHITECTURE.md) — компоненты, поток данных,
  открытые технические вопросы.
- [FILE_FORMATS.md](docs/FILE_FORMATS.md) — форматы Frostbite (superbundle,
  cas, ebx, res, chunk) и форматы модов (.fbmod и наш собственный, если
  потребуется).
- [ROADMAP.md](docs/ROADMAP.md) — этапы разработки.
- [CONTRIBUTING.md](../ea_mod_manager/CONTRIBUTING.md) — как участвовать,
  стиль кода, процесс review.

## Стек

- **Rust** — ядро: парсинг форматов Frostbite, патчинг, CLI.
- **Tauri** — GUI-обвязка (WebView + Rust backend), нативная сборка под
  Linux (AppImage/Flatpak), без Electron-overhead.

## Лицензия

MIT, см. [LICENSE](LICENSE).
