# Руководство по сборке и валидации AmeOS на реальном железе

Пошаговый маршрут от сборки desktop-образа на FreeBSD-машине до первого входа в
`AmeDE`, проверки периферии и сохранения протокола тестирования.

## 1. Сборка desktop ISO / USB на FreeBSD/amd64

```sh
# В чистом клоне репозитория AmeOS
git status --short

# Проверка окружения (место, RAM, pkg, cargo)
sh ameos/scripts/build-release.sh --check \
    --profile desktop-amd64 --with-rust-bins --jobs 4 \
    --workdir /var/tmp/ameos-desktop-001

# Полная сборка disc1.iso и memstick.img со всеми пакетами, overlay и бинарниками
sh ameos/scripts/build-release.sh \
    --profile desktop-amd64 --with-rust-bins --jobs 4 \
    --workdir /var/tmp/ameos-desktop-001
```

Опциональная подпись контрольных сумм через `signify(1)`:

```sh
sh ameos/scripts/sign-release.sh --keygen \
    --seckey /secure/ameos-0.3.sec --pubkey /secure/ameos-0.3.pub
sh ameos/scripts/build-release.sh --profile desktop-amd64 --with-rust-bins \
    --sign-key /secure/ameos-0.3.sec --workdir /var/tmp/ameos-desktop-002
```

## 2. Запись USB-флешки и установка

```sh
# На FreeBSD (замените da0 на реальное USB-устройство)
dd if=/var/tmp/ameos-desktop-001/artifacts/AmeOS-0.3-dev-amd64-memstick.img \
    of=/dev/da0 bs=4M conv=sync status=progress
```

1. Загрузитесь с флешки в UEFI (предпочтительно) и выберите **Auto (ZFS)** в
   `bsdinstall` — это автоматически откроет поддержку ZFS Boot Environments
   (`ame-loader` и `ame-be`).
2. Создайте обычного пользователя в установщике (и включите в `wheel`).
3. В конце установки хук `/usr/libexec/bsdinstall/local.post-configure`
   автоматически применит overlay, развернёт desktop-пакеты без сети и включит
   `seatd`.

## 3. Первая настройка после перезагрузки

Под `root` (или через `sudo`):

```sh
# 1. Зафиксировать чистую базовую точку отката ZFS BE
ame-be snapshot ameos-fresh-install

# 2. Настроить сеть / Wi-Fi (при необходимости)
ame-net status
ame-net scan
printf '%s\n' 'MY_WIFI_PASSWORD' | ame-net wifi-connect "MySSID" --passphrase-stdin

# 3. Установить графический драйвер DRM для вашей видеокарты (примеры):
#    pkg install drm-kmod   # затем sysrc kld_list+=i915kms / amdgpu

# 4. Пройти мастер настройки пользователя (группа video, тема, раскладка, пароль)
ameos-setup-user --user <username>
```

## 4. Запуск и проверка `AmeDE`

Перезайдите под обычным пользователем (чтобы вступила в силу группа `video`):

```sh
# Запустить Wayfire + AmeDE
amede-session
```

Чеклист проверки в сессии:
- [ ] Верхняя панель: живые часы с местным временем, статус сети/звука/батареи.
- [ ] Центр управления (`C` или клик по статус-плашке): кнопки `−5%` / `Без звука` / `+5%`, шкала ОЗУ, аптайм.
- [ ] Переключение тем (`1` / `2` / `3` или `ame-theme sakura`): цвета `AmeDE`, `foot` (`T`) и рамки `Wayfire` меняются синхронно.
- [ ] Раскладки (`Alt+Shift`) и настройка через `ame-locale` / HiDPI-масштаб через `ame-display set <OUTPUT> --scale 1.25 --apply`.
- [ ] Уведомления (`N` и `ame-notify "Тест" "Работает"`) и экран блокировки (`L`, пароль `amede --set-passcode`).
- [ ] Меню питания (`⏻`): Сон (`acpiconf -s 3` после блокировки), Завершить сеанс (`Q`), Перезагрузка/Выключение (двойной клик).

## 5. Сбор отчёта об оборудовании

```sh
ameos-hw-report --output ~/ameos-hw-validation.md
```

По умолчанию `ameos-hw-report` автоматически скрывает MAC-адреса, внешние IP и
SSID Wi-Fi — готовый Markdown-файл можно безопасно приложить к PR или добавить
в `ameos/docs/validation-*.md`.
