# План разработки

## 1. Основа проекта — текущая итерация

- [x] Зафиксировать исходную ревизию FreeBSD и целевую архитектуру.
- [x] Выделить слой AmeOS, описать границы компонентов.
- [x] Подготовить профиль консольного образа и скрипт сборки.
- [x] Добавить режим просмотра плана и проверки управления сборкой.
- [x] Добавить компактный профиль, проверку среды и native smoke без root.
- [x] Подтвердить полный процесс в FreeBSD VM (compact-amd64, 10 ноября 2026).
- [x] Загрузить ISO/USB, установить базу и перезагрузиться без сети
  (QEMU: BIOS/UEFI, USB через EHCI; установка BIOS/UFS).

Критерий завершения этапа: сохранённые образ, логи, контрольные суммы и протокол
успешной загрузки/установки для конкретного коммита и хоста.

Критерий выполнен для `compact-amd64`; см. [протокол](validation-2026-11.md).
Ошибки чтения через xHCI в QEMU TCG остаются открытым ограничением проверки.

## 2. Оформление и интеграция системы

- [x] Версия продукта отдельно от версии ядра (`AMEOS_VERSION` в профилях,
  `@AMEOS_VERSION@` в overlay).
- [x] `etc/os-release` и `etc/motd` через overlay с подстановкой токенов.
- [x] Скрипт применения overlay (`apply-overlay.sh`) с режимом `--dry-run`.
- [x] Загрузочные ресурсы (`rc.conf.local`, `loader.conf.local`) и терминальное
  меню загрузки `ame-loader` (`v0.2-b-amd64`, `rc.d/ame-loader`, `build-loader.sh`).
- [x] Проверяемый профильно-зависимый механизм overlay: `apply-overlay.sh`
  (разделение Console/Desktop, упаковка `<release>-overlay.tar` в `build-release.sh`,
  `apply-overlay.test.mjs` в CI).
- [x] Пакетная база — официальный FreeBSD pkg; upstream — 16.0-CURRENT.
  Профиль `desktop-amd64` с `WITH_PACKAGES=yes` и конфигурацией репозитория
  в `etc/pkg/AmeOS.conf` (overlay). `build-release.sh` поддерживает оба
  режима: без pkg (консольные профили) и с pkg (desktop).

## 3. Прототип AmeDE

- [x] Программный графический API на Rust и SSE2 для смешивания слоёв на amd64.
- [x] Оконный прототип с панелью, доком, запуском терминала и переключением Amaterasu/Sakura/OLED.
- [x] Wayfire 0.8.1+ (официальный FreeBSD порт) как стандартный Wayland-compositor для AmeDE.
- [x] Конфиг Wayfire с автозапуском AmeDE и XWayland для совместимости.
- [x] Сессия-скрипт `amede-session` и XDG session registration (`amede.desktop`).
- [x] Документация: этапы и решения Wayfire-интеграции (см. [stage3-wayfire.md](stage3-wayfire.md)).
- [x] Сохранение выбранной темы между запусками (`$XDG_CONFIG_HOME/amede/theme`).
- [x] Валидируемый манифест пакетов `desktop-amd64.pkglist` и установщик `install-desktop-packages.sh`.
- [x] Проверить на Xvfb (автоматический CI job `amede-xvfb-smoke` в `ameos-checks.yml`); проверка на физических хостах с GPU — по [руководству валидации](hardware-validation-guide.md).
- [x] Системные уведомления и блокировка экрана (очередь/срочность/DND/spool в `notifications.rs`, экран блокировки, SHA-256 код доступа и OLED-защита от выгорания в `lock.rs`).
- [x] Автоматическое включение пакетов в desktop-образ (`stage-desktop-packages.sh`, интеграция в `build-release.sh` с встраиванием офлайн-репозитория и `bsdinstall` hook `local.post-configure` в `disc1.iso`/`memstick.img`, поддержка `--packages-dir`, `--no-stage-packages` и `--with-rust-bins`).

Критерий: образ загружается в VM, пользователь входит в AmeDE, запускает
приложения, переключает темы с сохранением выбора и завершает сеанс.

## 4. Повседневная работа

- [x] Индикаторы сети (`ifconfig`), звука (`mixer`), батареи (`sysctl hw.acpi.battery.*`), живые часы (TZif/DST) и меню сеанса/питания в `AmeDE`, CLI `ame-notify` и `--set-passcode`.
- [x] Единая система тем `ameos/themes/` (`Amaterasu`/`Sakura`/`OLED`) с автосинхронизацией `AmeDE`, `foot` и `Wayfire` (`ame-theme`).
- [x] Локализация RU/EN/JA: раскладка `us,ru` (`Alt+Shift`) в Wayfire, `ame-locale`, безопасная загрузка `locale.env` и `fcitx5` в `amede-session`, манифест японских шрифтов и IME `ameos/packages/i18n-ja.pkglist`.
- [x] Мастер первичной настройки пользователя `ameos-setup-user` (группа `video` для DRM/Wayfire, тема, раскладка, код блокировки).
- [x] Нативные рецепты FreeBSD `.pkg` (`ameos/ports/build-pkgs.sh` для `ameos-themes`, `ameos-base`, `ameos-loader`, `ameos-desktop` + workflow `build-ameos-pkgs.yml` на `vmactions/freebsd-vm`).
- [x] Подпись контрольных сумм релизов через `signify(1)` (`sign-release.sh` + `--sign-key` в `build-release.sh`), помощник ZFS Boot Environment `ame-be`, менеджер транзакционных обновлений/отката `ame-update` и сборщик отчётов оборудования `ameos-hw-report`.
- [x] Центр управления `AmeDE` (регулировка громкости и яркости `backlight(8)`, шкала ОЗУ, аптайм, быстрые действия), динамический XDG `.desktop`-лаунчер + утилиты `ame-display` (мультимониторность/дробный масштаб) и `ame-net` (FreeBSD Wi-Fi/DHCP/DNS).
- [x] Воспроизводимый протокол установки, обновления и отката ([update-rollback.md](update-rollback.md)) и таблица матрицы оборудования с регламентом ACPI S3 ([hardware-matrix.md](hardware-matrix.md)).
- [ ] Полевые прогоны на физических ПК/ноутбуках с заполнением строк в [матрице проверенного оборудования](hardware-matrix.md) (по [руководству](hardware-validation-guide.md)).

Критерий: опубликованы воспроизводимый протокол установки/обновления/отката и
матрица проверенного оборудования (программная часть этапа завершена; осталось
добавить отчёты прогонов на физическом железе). Даты релизов пока не назначены.
