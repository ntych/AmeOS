# Протокол установки, обновления и отката AmeOS

Воспроизводимый регламент безопасной эксплуатации AmeOS на FreeBSD/amd64 с
использованием ZFS Boot Environments (`ame-be`), транзакционных обновлений
(`ame-update`), нативных пакетов FreeBSD `.pkg` (`ameos/ports/`) и криптографической
проверки релизов (`signify(1)`).

## 1. Проверка подписи релиза перед установкой или обновлением

На любой FreeBSD-машине с публичным ключом релиза (`ameos-*.pub`):

```sh
ame-update verify-release \
    --pubkey /etc/pkg/keys/ameos-0.3.pub \
    --artifacts-dir /path/to/ameos-release-artifacts
```

Команда проверяет подписи `CHECKSUM.SHA256.sig` (и `CHECKSUM.SHA512.sig`, если
присутствует) и сверяет хэши всех перечисленных в манифесте `.iso`/`.img`/`.tar`
файлов через `signify(1)`.

## 2. Базовая установка и фиксация «золотой» точки отката

1. Установите систему с `disc1.iso` или `memstick.img` (предпочтительно UEFI +
   **Auto (ZFS)** в `bsdinstall`, чтобы работали ZFS Boot Environments).
2. На первом запуске под `root` зафиксируйте чистую базовую среду загрузки:

```sh
ame-be doctor
ame-be snapshot ameos-baseline
ame-be list
```

3. Настройте сеть (`ame-net`), видеодрайвер (`drm-kmod`) и обычного пользователя
   (`ameos-setup-user --user <username>`). Подробный пошаговый чеклист — в
   [руководстве по валидации на железе](hardware-validation-guide.md).

## 3. Установка или обновление собственных пакетов AmeOS (`.pkg`)

### Из артефактов GitHub Actions (без VPS и локальной сборки)

Workflow `.github/workflows/build-ameos-pkgs.yml` собирает на бесплатном раннере
через `vmactions/freebsd-vm` готовый локальный `pkg`-репозиторий с 4 пакетами:

- `ameos-themes` — канонические токены тем `Amaterasu`, `Sakura`, `OLED`;
- `ameos-base` — системные утилиты `ame-net`, `ame-be`, `ame-update`, `ameos-hw-report`;
- `ameos-loader` — загрузочное TUI-меню `ame-loader` и `rc.d`-сервис;
- `ameos-desktop` — оболочка `AmeDE`, сессия `Wayfire`, `ame-notify`, `ame-theme`, `ame-locale`, `ame-display`, `ameos-setup-user`.

После распаковки скачанного архива в `/var/db/ameos-local-pkg`:

```sh
pkg add /var/db/ameos-local-pkg/ameos-themes-*.pkg \
        /var/db/ameos-local-pkg/ameos-base-*.pkg \
        /var/db/ameos-local-pkg/ameos-loader-*.pkg \
        /var/db/ameos-local-pkg/ameos-desktop-*.pkg
```

## 4. Транзакционное обновление системы (`ame-update`)

### Проверка доступных обновлений (без изменений)

```sh
ame-update status
ame-update check
```

### Пробный прогон (`--dry-run`)

```sh
ame-update upgrade --keep-be 5 --dry-run
```

### Боевое обновление с автоматическим снимком ZFS BE

```sh
ame-update upgrade --keep-be 5
```

Что происходит автоматически:
1. `ame-update` проверяет `bectl check` и создаёт точку отката
   `ameos-pre-update-YYYYMMDD-HHMMSS` через `ame-be snapshot`. Если на ZFS-хосте
   создание снимка не удалось — обновление **немедленно прерывается** до вызова `pkg`.
2. Выполняется `pkg upgrade` (с флагом `-y`, если передан `--yes`).
3. После успешного обновления старые снимки `ameos-pre-update-*` сверх `--keep-be N`
   очищаются через `ame-be prune`, причём активные среды (`N`, `R`, `T`) всегда
   защищены от удаления.
4. В конце выводится точная команда мгновенного отката.

На хостах с UFS (без ZFS BE) `ame-update upgrade` предупреждает о пропуске снимка
или позволяет явно передать `--no-be`.

## 5. Откат после неудачного обновления

### Из работающей системы

```sh
# Откат к последнему пред-обновленческому снимку (одноразовая проверка при следующем старте)
ame-update rollback --temp

# Постоянный откат к конкретному Boot Environment
ame-update rollback ameos-pre-update-20261218-200000
shutdown -r now
```

### Если система не загружается в рабочее состояние

1. В меню загрузчика FreeBSD (`loader`) выберите **Boot Environments** →
   `ameos-pre-update-...` (или `ameos-baseline`).
2. После успешной загрузки закрепите рабочую среду как постоянную:

```sh
ame-be activate ameos-pre-update-20261218-200000
```
