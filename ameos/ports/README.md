# Нативные пакеты FreeBSD (`.pkg`) для AmeOS

Этот каталог содержит манифесты (`MANIFEST.in`), списки файлов (`pkg-plist`) и
сборочный скрипт `build-pkgs.sh` для упаковки собственных компонентов AmeOS в
нативные пакеты FreeBSD (`pkg create`) с установкой в `/usr/local` (и системные
конфиги/rc.d по стандартным путям `/etc`).

## Пакеты

| Пакет | Origin | ABI | Содержимое |
|---|---|---|---|
| `ameos-themes` | `x11-themes/ameos-themes` | `FreeBSD:*:*` | Канонические темы `/usr/local/share/ameos/themes/{amaterasu,sakura,oled}.theme` |
| `ameos-base` | `sysutils/ameos-base` | `FreeBSD:*:*` | Системные утилиты `ame-be`, `ame-net`, `ame-update`, `ameos-hw-report` |
| `ameos-loader` | `sysutils/ameos-loader` | `FreeBSD:16:amd64` | `/usr/local/sbin/ame-loader`, `/etc/rc.d/ame-loader` |
| `ameos-desktop` | `x11/ameos-desktop` | `FreeBSD:16:amd64` | `amede`, `amede-session`, `ame-notify`, `ame-theme`, `ame-locale`, `ame-display`, `ameos-setup-user`, `amede.desktop`, `wayfire-amede.ini`, `foot.ini` (зависит от `ameos-themes`, `wayfire`, `wlr-randr`, `foot`, `seatd`, `dejavu`, `liberation-fonts-ttf`) |

## Использование

```sh
# 1. Проверить план и валидность всех рецептов (на любой POSIX-ОС, офлайн)
sh ameos/ports/build-pkgs.sh --plan
sh ameos/ports/build-pkgs.sh --validate

# 2. Собрать stage-деревья и +MANIFEST без вызова FreeBSD pkg
sh ameos/ports/build-pkgs.sh --stage-only --packages ameos-themes --outdir /tmp/ameos-pkgs

# 3. На FreeBSD: скомпилировать Rust-бинарники и собрать нативные .pkg + локальный repo
sh ameos/scripts/build-loader.sh --destdir /tmp/rust-stage
sh ameos/scripts/build-desktop.sh --destdir /tmp/rust-stage
sh ameos/ports/build-pkgs.sh --build --pkg-repo \
    --loader-bin /tmp/rust-stage/usr/local/sbin/ame-loader \
    --desktop-bin /tmp/rust-stage/usr/local/bin/amede \
    --outdir /tmp/ameos-pkg-out
```

### Версионирование FreeBSD `pkg`

В формате версий `pkg-version(8)` символ `-` зарезервирован как разделитель
имени пакета и версии (`<name>-<version>.pkg`). Поэтому версия профиля вроде
`0.3-dev` автоматически нормализуется в `0.3.dev` (либо задаётся явно через
`--version`).
