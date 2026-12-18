# Модули ядра FreeBSD на Rust (`ameos/kmod/`)

Этот каталог содержит переписанные на `#![no_std]` Rust облегчённые некритичные
драйверы FreeBSD в виде **внешних загружаемых KLD-модулей (`.ko`)**. Исходное
дерево ядра FreeBSD (`sys/`) при этом не модифицируется, поэтому обновления
upstream FreeBSD проходят без конфликтов.

## Состав драйверов

| Модуль | Аналог в FreeBSD | Интерфейс в системе | Что улучшено в Rust |
| --- | --- | --- | --- |
| `ame_null` (`ame-null/`) | `sys/dev/null/null.c` | `/dev/ame/null`, `/dev/ame/zero`, `/dev/ame/full` | Безопасные ограничения чанков `zero_read`, строгий разбор `ioctl` и `kqfilter` |
| `ame_backlight` (`ame-backlight/`) | `sys/dev/backlight/backlight.c` | `/dev/ame/backlight0`, `dev.ame_backlight.{brightness,nlevels}`, tunable `dev.ame_backlight.levels` (ABI `backlight(8)`) | Исправлена ошибка апстрима (`backlight.c:62,94` с неинициализированным `error` на неизвестный `ioctl` → детерминированный `ENOIOCTL`), валидация `0..=100` и привязка к дискретным уровням через `ame_backlight_set_levels` |
| `ame_led` (`ame-led/`) | `sys/dev/led/led.c` | `/dev/ame/led/status`, `dev.ame_led.status` | Фиксированный буфер без динамических `sbuf`-аллокаций, полная поддержка `0`/`1`/`f`/`d`/`s`/`m` (Морзе) и 10 Гц автомата; исправлен баг апстрима `led.c:172` (`*s <= 'u'` → строго `b'u'`) |
| `ame_coretemp` (`ame-coretemp/`) | `sys/dev/coretemp/coretemp.c` | `dev.cpu.N.ame_coretemp.{temperature,delta,resolution,tjmax,throttle_log}` | Чистый `#![no_std]` декодер Intel DTS/PECI (`TjMax`, децикельвины, троттлинг) в безопасном read-only режиме наблюдения без перехвата аппаратных защёлок штатного `coretemp(4)` |

Все устройства используют пространство имён `ame_*` / `/dev/ame/*`, поэтому
загрузка модулей через `kldload` безопасна и не конфликтует со встроенными
драйверами базовой FreeBSD.

## Требования к kernel-mode ABI на FreeBSD/amd64

Ядро FreeBSD на `amd64` (`sys/conf/kern.mk`) запрещает FPU/MMX/SSE, red-zone и
таблицы раскрутки, а загружаемые KLD-модули размещаются в верхних 2 ГиБ адресного
пространства (`-mcmodel=kernel`). Поэтому каждый Rust-модуль компилируется под
официальный soft-float таргет `x86_64-unknown-none`:

```sh
rustc --target x86_64-unknown-none --crate-type=lib --emit=obj --edition=2021 -O \
  -C panic=abort -C code-model=kernel -C relocation-model=static \
  -C force-unwind-tables=no --cfg kmod src/lib.rs -o <kmod>_rs.o
```

Автотест `ameos/tests/kmod.test.mjs` разбирает скомпилированные ELF64 `.o` и
проверяет:
- формат `ELF64 LE ET_REL EM_X86_64`;
- строгое соответствие релокаций белому списку загрузчика FreeBSD (`sys/amd64/amd64/elf_machdep.c:elf_reloc_internal()` — запрещены `R_X86_64_GOTPCREL`, `R_X86_64_32` и др.);
- **отсутствие** неразрешённых зависимостей на `core::panicking::*` / `std::*` / `_Unwind_*`;
- наличие всех экспортируемых C ABI символов.

## Проверка и сборка

```sh
# 1. Host unit-тесты всех 4 драйверов (Windows / Linux / macOS / FreeBSD)
cargo test --manifest-path ameos/kmod/Cargo.toml

# 2. Сборка kernel-mode ELF64 .o и ABI-проверка (нужен таргет x86_64-unknown-none)
sh ameos/kmod/build-kmod.sh --build-obj --outdir /tmp/ameos-kmod-obj
node ameos/tests/kmod.test.mjs

# 3. На FreeBSD/amd64 (с установленными исходниками ядра /usr/src/sys или <repo>/sys):
sh ameos/kmod/build-kmod.sh --build-ko --outdir /tmp/ameos-kmod-ko

# 4. Безопасная проверка загрузки/выгрузки модулей на FreeBSD:
kldload /tmp/ameos-kmod-ko/ame_null.ko
kldload /tmp/ameos-kmod-ko/ame_backlight.ko
kldload /tmp/ameos-kmod-ko/ame_led.ko
kldload /tmp/ameos-kmod-ko/ame_coretemp.ko
backlight -f /dev/ame/backlight0 65
printf 'm... --- ...' > /dev/ame/led/status
sysctl dev.ame_backlight.brightness dev.ame_led.status
kldunload ame_coretemp ame_led ame_backlight ame_null
```
