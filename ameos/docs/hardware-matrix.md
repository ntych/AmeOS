# Матрица проверенного оборудования AmeOS

Таблица фиксирует подтверждённые стенды (виртуальные машины и физические ПК/ноутбуки),
прошедшие установку, запуск `AmeDE`, проверку сна/возобновления (ACPI S3) и отката
через ZFS Boot Environments.

Сбор обезличенного отчёта на новой машине:

```sh
ameos-hw-report --output ~/ameos-hw-validation.md
```

## Сводная матрица

| Дата | Профиль / Коммит | Стенд (CPU / GPU / Wi-Fi / RAM) | Прошивка / ФС | Установка без сети | Wayfire + AmeDE | Звук / Яркость | Сеть (`ame-net`) | Сон/выход (`acpiconf -s 3`) | Откат (`ame-be`) | Статус и отчёт |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2026-11-10 | `compact-amd64` / `284a761c` | QEMU TCG amd64 (2 vCPU / VGA / — / 3 ГБ) | BIOS & UEFI / UFS | ✅ disc1 + memstick (EHCI) | — (консольный профиль) | — | — | — | — (UFS) | ✅ Подтверждено ([validation-2026-11.md](validation-2026-11.md)) |
| 2026-12-18 | `desktop-amd64` / CI | GitHub Actions `ubuntu-latest` + Xvfb | — | ✅ stage/overlay dry-run | ✅ `amede` Xvfb smoke + 3 темы | ✅ парсеры/unit | ✅ 18 unit checks | — | ✅ `ame-be` unit | ✅ Автопроверка CI ([ameos-checks.yml](../../.github/workflows/ameos-checks.yml)) |
| *Ожидает* | `desktop-amd64` | Физический ПК / ноутбук (Intel/AMD DRM + Wi-Fi) | UEFI / ZFS | ⬜ | ⬜ | ⬜ | ⬜ | ⬜ | ⬜ | Заполняется по [руководству](hardware-validation-guide.md) |

## Протокол проверки сна и возобновления (ACPI S3)

Выполняется на физическом оборудовании перед добавлением строки в таблицу выше:

1. Проверьте поддерживаемые состояния сна FreeBSD:
   ```sh
   sysctl hw.acpi.supported_sleep_state hw.acpi.suspend_state
   ```
2. Зафиксируйте состояние до сна (интерфейсы, аудио, яркость, дисплеи):
   ```sh
   ame-net status
   ame-display status
   backlight -q || true
   ```
3. Запустите сон из меню питания `AmeDE` (`⏻ → Сон`) или вручную:
   ```sh
   acpiconf -s 3
   ```
4. После пробуждения убедитесь, что:
   - экран остался заблокирован экраном блокировки `AmeDE` (блокировка срабатывает
     до ухода в `acpiconf -s 3`);
   - после разблокировки Wayfire/DRM и подсветка восстановились без артефактов;
   - `ame-net status` восстановил Wi-Fi/DHCP;
   - `mixer -o` и регулировка громкости/яркости в Центре управления продолжают работать.
5. Снимите обезличенный отчёт `ameos-hw-report --output ameos/docs/validation-<host>.md`
   и добавьте строку в таблицу выше.
