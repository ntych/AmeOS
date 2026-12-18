# Оформление AmeOS

Единый источник палитр и дизайн-токенов для `AmeDE`, терминала `foot` и
композитора `Wayfire`.

## Доступные темы

| ID | Название | Характер | Защита OLED |
|---|---|---|---|
| `amaterasu` | **Amaterasu** *(по умолчанию)* | Глубокая фиолетовая ночь, акцент `#bea5ff` | Нет |
| `sakura` | **Sakura** | Тёплый сливово-розовый градиент, акцент `#ffb1c8` | Нет |
| `oled` | **OLED** | Истинно чёрный `#000000`, серебристый акцент `#c5cfdd`, тонкая 1 px рамка | Да (`oled_protection=true`) |

Канонические определения хранятся в этом каталоге (`amaterasu.theme`,
`sakura.theme`, `oled.theme`), встраиваются в `amede` на этапе сборки и
устанавливаются в `/usr/local/share/ameos/themes/` для desktop-профилей через
`apply-overlay.sh`.

## Схема токенов (`*.theme`)

Файлы используют простой формат `key=value` с комментариями `#` (без внешних
зависимостей, одинаково читаются из Rust и POSIX `sh`):

- **Метаданные:** `id`, `name`, `oled_protection`
- **Поверхности и текст:** `bg`, `surface`, `surface_alt`, `surface_hover`,
  `surface_elevated`, `icon_bg`, `logo_inner`, `border`, `fg`, `muted`,
  `accent`, `accent_soft`
- **Семантические состояния:** `ok`, `warn`, `danger`, `danger_soft`,
  `danger_text`
- **Экран блокировки и OLED:** `lock_veil`, `lock_card`, `oled_dim_fg`,
  `oled_dim_sub`
- **Типографика и радиусы:** `font_sans`, `font_mono`, `font_size_ui`,
  `font_size_mono`, `radius_panel`, `radius_card`, `radius_control`,
  `spacing_unit`
- **Процедурные обои:** `wallpaper_sky`, `wallpaper_horizon`, `wallpaper_sun`,
  `wallpaper_ridge_1` .. `wallpaper_ridge_4`
- **Терминал (`foot`):** `term_alpha`, `term_bg`, `term_fg`, `term_cursor_fg`,
  `term_cursor_bg`, `term_selection_fg`, `term_selection_bg`,
  `term_regular0..7`, `term_bright0..7`
- **Композитор (`Wayfire`):** `wf_bg_color`, `wf_active_color`,
  `wf_inactive_color`, `wf_border_size`

## Автоматическая синхронизация

При переключении темы в `AmeDE` (`1`/`2`/`3` или кнопки панели), при запуске
интерактивной сессии `AmeDE` или при вызове утилиты `ame-theme` атомарно
обновляются:

1. `$XDG_CONFIG_HOME/amede/theme` — выбранная тема (запущенный `AmeDE`
   подхватывает внешнее изменение файла в течение 1 с без перезапуска).
2. `$XDG_CONFIG_HOME/foot/ameos-theme.ini` — сгенерированная палитра `foot`
   (`[main]` + `[colors-dark]`). Если пользовательский
   `$XDG_CONFIG_HOME/foot/foot.ini` ещё не существует, он создаётся
   автоматически с директивой `include=...` только **после** записи
   `ameos-theme.ini`. Существующий `foot.ini` пользователя не перезаписывается.
3. `$XDG_CONFIG_HOME/wayfire/ameos-theme.ini` — фрагмент цветов `[core]` и
   `[decoration]` в формате RGBA `0.000..1.000`. Дополнительно в
   пользовательском `wayfire.ini` (или `wayfire-amede.ini`) аккуратно
   обновляются только цветовые ключи `background_color`, `active_color`,
   `inactive_color` и `border_size`, сохраняя остальные настройки и комментарии.

## Утилита `ame-theme`

Устанавливается в `/usr/local/bin/ame-theme` для desktop-профилей:

```sh
ame-theme list           # список доступных тем
ame-theme current        # текущая активная тема
ame-theme show sakura    # краткая сводка токенов темы
ame-theme set sakura     # переключить тему и синхронизировать foot/Wayfire
ame-theme oled           # сокращённая форма set
ame-theme sync           # пересинхронизировать foot/Wayfire из текущей темы
```

Для `OLED` палитра `#000000` (включая `term_alpha=1.00` и 1 px рамку окон)
работает совместно с затемнением простоя, сдвигом пикселей и гашением экрана
блокировки в `AmeDE` (`src/lock.rs`); одна палитра не заменяет защиту от
выгорания.
