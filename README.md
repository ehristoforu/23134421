<p align="center"><img src="https://raw.githubusercontent.com/ehristoforu/23134421/main/assets/ramster.png" width="160" alt="ramster logo"></p>

# ramster

Лёгкий кроссплатформенный менеджер памяти и early-OOM guard для Linux и Windows 11. Один бинарник: CLI, TUI и системный трей без внешних зависимостей.

`ramster` следит за свободной RAM, swap/zram, PSI (Linux) и commit charge (Windows), освобождает рабочие наборы, замораживает фоновые приложения, безопасно завершает прожорливые процессы и умеет включать сжатие памяти.

## Установка одной командой

Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/ehristoforu/23134421/main/install.sh | sudo bash
```

Windows PowerShell от имени администратора:

```powershell
irm https://raw.githubusercontent.com/ehristoforu/23134421/main/install.ps1 | iex
```

Установщик скачивает последний релиз, ставит бинарник, включает системный сервис и запускает авто-режим. Linux-установщик использует `.deb` на Debian/Ubuntu и raw-бинарник на остальных системах.

## Сборка

```bash
cargo build --release
```

Без уведомлений:

```bash
cargo build --release --no-default-features
```

Требуется Rust 1.95+. На Windows нужен MSVC toolchain и Windows SDK.

## GitHub Actions

- `.github/workflows/tests-common.yml` — общие тесты (конфиг, политика, история, CLI, парсеры) на Linux и Windows.
- `.github/workflows/tests-linux.yml` — Linux-специфичные тесты `/proc`, cgroup, zram и реального снимка памяти.
- `.github/workflows/tests-windows.yml` — Windows-специфичные тесты Win32-снимка памяти и защитных списков.
- `.github/workflows/release-linux.yml` — ручной запуск: собирает `.deb` и `.AppImage` и публикует их в GitHub Release.
- `.github/workflows/release-windows.yml` — ручной запуск: собирает `ramster.exe` и публикует его в GitHub Release.

Все три тестовых workflow запускаются на каждый push и pull request.

Для ручных workflow нужно указать:

- `tag` — тег релиза, например `v0.1.0`;
- `prerelease` — галочка «это prerelease»;
- `release_notes` — описание; для переноса строки используйте `\n`.

## Быстрый старт

```bash
sudo ramster auto
```

`auto` — основной режим: проверяет RAM/swap/zram/PSI/commit, при необходимости включает сжатие, освобождает память, замораживает фоновые приложения, убивает опасные процессы и размораживает приложения после стабилизации. `guard` оставлен как алиас.

Разовый прогон и диагностика:

```bash
sudo ramster auto --once
sudo ramster status
sudo ramster top --limit 15
```

Установщики добавляют фоновый демон в автозапуск графической сессии. Режим сохраняется между запусками: если включить `ramster on --mode auto`, после следующего входа демон продолжит работать в auto.

Для headless-сервера без графической сессии доступен отдельный системный сервис:

```bash
sudo ramster service install --system
sudo ramster service status --system
```

Не запускайте системный сервис и пользовательский фоновый демон одновременно. На Windows запускайте админские команды из терминала Administrator. Команды, меняющие память или процессы, по умолчанию требуют root/Administrator.

## Команды

```
ramster
ramster status [--watch] [--interval 1s]
ramster top [--limit 15] [--sort rss|growth|cpu]
ramster tui [--interval 1s]
ramster on --mode auto|manual|manual-safe|manual-aggressive|manual-gaming|manual-server
ramster off
ramster clean [--working-sets] [--system-working-sets] [--standby] [--modified]
              [--file-cache] [--registry] [--combine] [--caches] [--slab] [--all]
              [--compact] [--yes] [--dry-run]
ramster trim [--idle] [--app NAME] [--pid PID] [--bytes N] [--fraction 0.5] [--dry-run]
ramster snooze [--app NAME] [--pid PID] [--dry-run]
ramster freeze <pid|name> [--tree] [--hold 30s] [--reason TEXT]
ramster thaw <pid|name>|--all
ramster undo
ramster kill <pid|name> [--tree] [--signal term|kill] [--yes] [--dry-run]
ramster kill --dangerous [--top N] [--yes] [--dry-run]
ramster kill --bloat [--yes] [--dry-run]
ramster auto [--once] [--dry-run] [--profile safe|balanced|aggressive]
ramster guard [--once] [--dry-run] [--profile safe|balanced|aggressive]
ramster admit [--need 2G] [--] <command...>
ramster compress status
ramster compress enable [--backend zram|zswap|auto] [--algo zstd] [--size 50%]
                        [--max-pool 20] [--persist] [--yes]
ramster compress disable [--yes]
ramster config path|show|init|edit
ramster config set <key> <value>
ramster protect list|add <pattern>|remove <pattern>
ramster bloat list|freeze|kill [--yes] [--dry-run]
ramster history [--limit N] [--since 1h]
ramster run --memory 4G [--cpu 75] [--swap 0] -- <command...>
ramster limit <app> --memory 4G [--cpu 75] [--swap 0] [--save]
ramster unlimit <app>
ramster profile list|show <name>|apply <name> [--yes] [--dry-run]
ramster service install|uninstall|start|stop|status [--system]
```

Глобальные флаги: `--config PATH`, `--system`, `--json`, `--no-color`.

Коды выхода: `0` — успех, `1` — ошибка, `75` — `admit` не разрешил запуск.

## Что делает

### Наблюдение

`status` показывает RAM, swap, zram, PSI, commit charge и состояние сжатия. `top` сортирует процессы по RSS, CPU или росту за секунду. `--json` даёт машиночитаемый вывод.

### Очистка и trim

Linux:

- `clean --caches|--slab|--all` делает `sync` и `drop_caches` (нужен root).
- `clean --compact` пишет в `compact_memory`.
- `clean` без флагов безопасно вызывает `memory.reclaim` для idle cgroup.
- `trim` освобождает память через `memory.reclaim`.

Windows:

- `clean --working-sets` вызывает `EmptyWorkingSet` для idle-процессов.
- `--system-working-sets`, `--standby`, `--modified`, `--file-cache`, `--registry`, `--combine` используют `NtSetSystemInformation` и требуют Administrator.
- `trim` вызывает `EmptyWorkingSet`.

Деструктивные операции требуют `--yes`. `--dry-run` показывает план.

### Freeze и thaw

Linux использует `cgroup.freeze`; если cgroup нет, для ручной команды доступен `SIGSTOP/SIGCONT`. Guard замораживает только процессы с cgroup, потому что иначе память не освобождается.

Windows использует `NtSuspendProcess`/`NtResumeProcess`. После заморозки рабочий набор выталкивается через `EmptyWorkingSet`.

`--hold 30s` записывает deadline в state-файл. Guard размораживает приложение после спада давления (auto-thaw). `undo` размораживает последнюю запись.

### Kill

Перед завершением проверяется `start_time`, чтобы не убить процесс с переиспользованным PID. Linux использует `pidfd` и `SIGTERM` → ожидание → `SIGKILL`. Windows отправляет `WM_CLOSE`, затем `TerminateProcess`.

`kill --dangerous` ранжирует процессы по росту RSS и размеру. `kill --bloat` берёт известные фоновые приложения.

### Guard

Цикл: снимок → policy → trim → freeze → kill → auto-thaw → history.

Пороги по умолчанию:

- RAM: warning при свободных `<15%`, kill при `<10%`.
- swap: kill-gate при `<5%`; zram: kill-gate при `<10%`.
- PSI: warning `some.avg10 > 40`, kill `> 85`.
- Windows commit: warning `85%`, kill `92%`.
- Freeze: максимум 3 приложения, hold 5 секунд, calm 30 секунд, cooldown 60 секунд.

`--profile safe|balanced|aggressive` перекрывает kill-порог RAM, PSI и порядок действий.

### Admit

```bash
ramster admit --need 2G
ramster admit --need 2G -- ./heavy-app
```

Проверяет запас с учётом резерва, PSI и commit. При отказе возвращает `75` и не запускает команду.

### Сжатие

Linux:

```bash
sudo ramster compress enable --backend zram --algo zstd --size 50% --persist
sudo ramster compress enable --backend zswap --max-pool 20 --persist
sudo ramster compress disable --yes
```

`ramster` не трогает уже активные внешние zram/zswap: если сжатие настроено дистрибутивом, `auto` использует его как есть, а не перезаписывает. Свои zram-устройства и systemd unit он создаёт отдельно и отключает только их. Если zram уже активен, `compress enable` не делает `swapoff` и не сбрасывает чужое устройство.

Для нового zram выбирается свободный `/dev/zramN`; `--persist` пишет unit с этим устройством. zswap настраивается через sysfs. Не включайте zram и zswap одновременно.

Windows:

```powershell
ramster compress status
ramster compress enable
ramster compress disable --yes
```

Используется MMAgent (`Get-MMAgent`, `Enable-MMAgent`, `Disable-MMAgent`). Нужен Administrator; алгоритм и размер задаёт Windows.

### Лимиты

Linux `run` и `limit` создают cgroup v2 с `memory.max`, `memory.high`, `memory.swap.max`, `cpu.max`. `limit` применяется к уже запущенным процессам, `--save` сохраняет правило в конфиг.

```bash
ramster run --memory 2G --cpu 50 -- ./build.sh
ramster limit firefox --memory 3G --cpu 80 --save
ramster unlimit firefox
```

Windows `run` использует Job Object. `limit` для уже запущенных процессов на Windows не поддерживается и возвращает явную ошибку.

### TUI

```bash
ramster tui
ramster tui --interval 500ms
```

Панельный полноэкранный дашборд в пастельно-оранжевой гамме с нативным рендером `assets/ramster.svg` (через `assets/ramster.png`) и без мерцания: ratatui перерисовывает только изменившиеся ячейки.

Разделы: **Dashboard**, **Processes**, **Modes**, **Logs**, **Settings**, **Help**. Работают клавиатура и мышь.

- Dashboard: RAM, swap/zram, графики RAM/PSI, анализатор, сжатие и действия.
- Processes: таблица процессов, сортировка, freeze/thaw/kill, thaw all.
- Modes: переключение `auto`, ручных встроенных и кастомных режимов, редактор кастомного режима.
- Logs: события фонового демона — анализ, смены режима, действия.
- Settings: пороги RAM/PSI, интервал, freeze hold, авто-сжатие; `s` сохраняет конфиг, `l` перечитывает.
- Подтверждение для kill, clean и переключения сжатия.
- Действия, меняющие память или процессы, выполняются в фоновом потоке и могут требовать root/Administrator.

Основные клавиши: `Tab`/`1-6` — разделы, `↑↓` — выбор, `Enter` — действие, `r`/`F5` — обновить, `q` — выход. В `Modes`: `n` — новый режим, `d` — удалить кастомный, `o` — off. Мышь: клик по вкладкам, кнопкам, строкам процессов, режимам и настройкам.

`ramster` без аргументов поднимает фоновый демон с треем и открывает TUI. Закрытие TUI не останавливает демон. Новые окна TUI читают общий `runtime.json` и `control.json` из state-каталога и сразу видят актуальный режим, счёт анализатора и логи.

### Трей и режимы

```bash
ramster on --mode auto
ramster on --mode manual-aggressive
ramster off
```

`on` запускает/находит фоновый демон, ставит режим и сразу обновляет трей. `off` не завершает приложение и не убирает трей — он только выключает автоматические действия, оставляя мониторинг. Меню трея содержит все встроенные режимы, открытие TUI, статус и завершение фонового приложения.

Авто-анализатор учитывает общий объём RAM, свободную память, PSI, commit charge, swap/zram, крупнейшие процессы и их OOM-вес. Итоговый score 0–100 и рекомендации пишутся в общий runtime, поэтому трей, TUI и `on/off` синхронизированы.

Установщики добавляют фоновый режим в автозапуск графической сессии: `/etc/xdg/autostart/ramster-tray.desktop` на Linux и ключ `HKLM\Software\Microsoft\Windows\CurrentVersion\Run` на Windows. Автозапуск поднимает `__daemon` с последним сохранённым режимом и сразу показывает иконку в трее.

### Protect и bloat

`protect add` добавляет шаблон в конфиг. Поддерживаются подстрока, префикс `^`, regex `/.../` и scoped-шаблон `@[cgroup]@ pattern`. Защищённые процессы не trim-ятся, не freeze-ятся и не kill-ятся.

`bloat list` показывает известные фоновые процессы. На Linux список пуст по умолчанию; добавляйте свои имена в `[bloat].safe_to_kill`.

## Конфиг

Пути по умолчанию:

- Linux user: `~/.config/ramster/config.toml`
- Linux system: `/etc/ramster/config.toml`
- Windows user: `%APPDATA%\ramster\config.toml`
- Windows system: `%ProgramData%\ramster\config.toml`
- История: `~/.local/state/ramster/history.jsonl` или `%LOCALAPPDATA%\ramster\history.jsonl`
- Состояние: `frozen.json`, `compression.json` в той же state-директории

Создать конфиг:

```bash
ramster config init
ramster config show
ramster config path
```

Пример:

```toml
[general]
interval_ms = 1000
notify = true
dry_run = false

[ram]
warn_min_free_percent = 15.0
kill_min_free_percent = 10.0
percent_base = "user_mem"
reclaimable_as_free_ratio = 0.25
commit_warn_percent = 85.0
commit_kill_percent = 92.0

[swap]
warn_min_free_percent = 15.0
kill_min_free_percent = 5.0

[zram]
warn_min_free_percent = 5.0
kill_min_free_percent = 10.0

[psi]
enabled = true
warn_max_percent = 40.0
kill_max_percent = 85.0
warn_signal = "some"
kill_signal = "some"
amount_to_free = "1GB"
warn_reset_percent = 20.0
kill_reset_percent = 62.5
kill_cooldown_ms = 30000
check_interval_ms = 5000

[actions]
order = ["trim", "freeze", "kill"]
sigterm_wait_ms = 5000
kill_strategy = "oom_score"
kill_until = "kill_threshold"
freeze_max_apps = 3
freeze_hold_secs = 5
freeze_calm_secs = 30
freeze_cooldown_secs = 60
idle_window_secs = 300
min_rss_bytes = 209715200
kill_targets = ["type=renderer", "-contentproc"]
allow_kill_outside_targets = false
protect = ["systemd", "gnome-shell", "plasmashell", "kwin", "explorer.exe", "dwm.exe", "csrss.exe", "winlogon.exe", "lsass.exe"]

[cleanup]
drop_caches = false
trim_idle = true

[compression]
backend = "auto"
algo = "zstd"
size_percent = 50
max_pool_percent = 20
resident_limit_percent = 0
auto_enable = true

[admit]
reserve_percent = 10
reserve_bytes = 536870912
deny_psi_some = 20.0
deny_commit_percent = 90.0

[bloat]
safe_to_kill = []

[limits.firefox]
memory = 3221225472
cpu_percent = 80
swap = 0

[profiles.safe]
ram_kill_min_free_percent = 8.0
psi_kill_max_percent = 70.0
order = ["trim", "freeze"]

[profiles.balanced]
ram_kill_min_free_percent = 10.0
psi_kill_max_percent = 85.0
order = ["trim", "freeze", "kill"]

[profiles.aggressive]
ram_kill_min_free_percent = 12.0
psi_kill_max_percent = 60.0
order = ["trim", "kill"]
```

Профильные поля перекрывают `[ram].kill_min_free_percent`, `[psi].kill_max_percent` и `[actions].order`. `profiles.*.apps` и `profiles.*.action` используются командой `ramster profile apply`.

## Платформы и ограничения

| Возможность | Linux | Windows 11 |
|---|---|---|
| RAM/swap/PSI | `/proc`, `/proc/pressure/memory` | `GlobalMemoryStatusEx`, `GetPerformanceInfo` |
| Очистка кэшей | `drop_caches`, `compact_memory` | memory lists, file cache, registry |
| Trim | `memory.reclaim` | `EmptyWorkingSet` |
| Freeze/thaw | cgroup v2, `SIGSTOP` fallback | `NtSuspendProcess`/`NtResumeProcess` |
| Kill | pidfd + start_time | `WM_CLOSE` + `TerminateProcess` |
| Сжатие | zram/zswap | MMAgent |
| Лимиты | cgroup v2 | Job Object только для `run` |
| Служба | systemd user/system | SCM |

Ограничения:

- Linux freeze без cgroup v2 не освобождает RAM; guard такие процессы не замораживает.
- Для `drop_caches`, `compact_memory`, zram/zswap и системной службы нужен root.
- Windows memory lists, file cache, registry и MMAgent требуют Administrator.
- Linux user-демон не управляет чужими и root-процессами.
- `NtSetSystemInformation`, `NtSuspendProcess` и `NtResumeProcess` — недокументированные, но стабильные ntdll-экспорты; при ошибке возвращается понятный статус.
- `kill` может привести к потере данных. Используйте `--dry-run`, `--yes` и protect-список.
- Windows `limit` для уже запущенных процессов не поддерживается; используйте `run`.
