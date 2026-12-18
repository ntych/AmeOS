# Компоненты AmeOS

Этот каталог содержит собственный слой проекта поверх дерева FreeBSD.

| Путь | Назначение | Состояние |
| --- | --- | --- |
| `base-revision` | Исходный коммит FreeBSD | Зафиксирован |
| `profiles/` | Состав и параметры сборки | `base-amd64`, `compact-amd64`, `v0.2-b-amd64`, `desktop-amd64` |
| `scripts/` | Сборка образов, overlay, `ame-loader`, `amede`, пакеты, `ame-theme`, `ame-locale`, `ame-display`, `ame-net`, `ame-update`, `ameos-setup-user`, `ame-be`, `ameos-hw-report`, `sign-release.sh` | Полная сборка `compact-amd64` подтверждена; полный набор CLI и desktop-автоматизации |
| `docs/` | Архитектура, сборка, дорожная карта, валидация, матрица железа, протокол обновлений | Актуальная документация |
| `graphics/` | Программный графический API (`ame-gfx`) | Буфер XRGB8888, композиция слоёв, SSE2 на amd64 |
| `desktop/` | Компоненты и сессия AmeDE (`amede`) | Панель, часы TZif, статус FreeBSD (`mixer`, `backlight`, `ifconfig`, ACPI/RAM), Центр управления, XDG-лаунчер, уведомления, блокировка/OLED, синхронизация тем |
| `loader/` | Интерактивное меню загрузки (`ame-loader`) | TUI-меню: выбор ядра, профили, ZFS BE, recovery и диагностика |
| `compatibility/` | Слой совместимости (`ame-compat`) | Минимальный ABI на C/C++/Rust и x86_64 ASM |
| `kmod/` | Загружаемые модули ядра FreeBSD на `#![no_std]` Rust | `ame_null`, `ame_backlight`, `ame_led`, `ame_coretemp` (внешние KLD `.ko` под `x86_64-unknown-none`, без правок `sys/`) |
| `themes/` | Общая система оформления | Канонические токены `amaterasu`, `sakura`, `oled` + синхронизация `AmeDE`/`foot`/`Wayfire` |
| `overlay/` | Системные конфиги и сервисы AmeOS поверх базы | Применяется через `apply-overlay.sh`, упаковывается при сборке |
| `packages/` | Манифесты пакетов FreeBSD `pkg` | `desktop-amd64.pkglist`, `i18n-ja.pkglist`, `stage-desktop-packages.sh`, `install-desktop-packages.sh` |
| `ports/` | Нативные рецепты FreeBSD `.pkg` | `ameos-themes`, `ameos-base`, `ameos-loader`, `ameos-desktop` и `build-pkgs.sh` (`pkg create`) |
| `tests/` | Автотесты сборки, overlay, пакетов, сессии, тем, локалей, BE, железа и подписи | Без компиляции FreeBSD |

Скрипт `build-release.sh` создаёт установочные носители средствами FreeBSD и
подготавливает архив рендеренного overlay (`*-overlay.tar`).
[Прототип AmeDE](desktop/README.md) и [загрузчик `ame-loader`](loader/README.md)
собираются из Rust-workspace `ameos/Cargo.toml`.

Полная сборка `compact-amd64` прошла на FreeBSD 15.0-RELEASE/amd64:
userland, GENERIC и четыре установочных носителя. SHA-256 и SHA-512 проверены.
Подробности: [протокол валидации](docs/validation-2026-11.md).

Shell-скрипты запускаются через `sh`; файлы этого каталога должны сохраняться
с переводами строк LF. Проверки без компиляции FreeBSD:

```sh
node ameos/tests/build-release.test.mjs
node ameos/tests/apply-overlay.test.mjs
node ameos/tests/amede-session.test.mjs
node ameos/tests/desktop-packages.test.mjs
node ameos/tests/ame-notify.test.mjs
node ameos/tests/ame-theme.test.mjs
node ameos/tests/ame-locale.test.mjs
node ameos/tests/ame-display.test.mjs
node ameos/tests/ame-net.test.mjs
node ameos/tests/ameos-setup-user.test.mjs
node ameos/tests/ports-pkg.test.mjs
node ameos/tests/ame-be.test.mjs
node ameos/tests/ame-update.test.mjs
node ameos/tests/hw-report.test.mjs
node ameos/tests/sign-release.test.mjs
sh ameos/scripts/check-desktop-packages.sh
sh ameos/scripts/check-desktop-packages.sh --manifest ameos/packages/i18n-ja.pkglist
sh ameos/ports/build-pkgs.sh --validate
node ameos/tests/kmod.test.mjs
cargo test --manifest-path ameos/kmod/Cargo.toml
cargo test --manifest-path ameos/Cargo.toml -p ame-gfx -p ame-loader
cargo test --manifest-path ameos/Cargo.toml -p amede --no-default-features
```

Полный маршрут сборки образов описан в [инструкции сборки](docs/build.md).
