# MediaConverter

Бесплатный конвертер изображений, видео и аудио для Windows 10/11 x64. Работает через контекстное меню Проводника, не требует прав администратора и доступа в интернет: движок FFmpeg уже входит в установщик.

> **[⬇ Скачать MediaConverterSetup-0.1.0.exe](https://github.com/maksilonnnn/MediaConverter/releases/download/v0.1.0/MediaConverterSetup-0.1.0.exe)**  
> Windows 10/11 x64 · версия 0.1.0 · ~60 МБ · [все релизы](https://github.com/maksilonnnn/MediaConverter/releases/latest) · [SHA-256](https://github.com/maksilonnnn/MediaConverter/releases/download/v0.1.0/SHA256SUMS.txt)

## Скачать и установить

1. Нажмите **«Скачать MediaConverterSetup-0.1.0.exe»** выше. Сохраните файл, например, в «Загрузки».
2. Запустите `MediaConverterSetup-0.1.0.exe` двойным щелчком.
   - Права администратора не запрашиваются.
   - Интернет для установки не нужен.
   - Установщик и программа не подписаны, поэтому SmartScreen может показать синее окно «Windows защитила ваш компьютер». Нажмите **«Подробнее» → «Выполнить в любом случае»**.
3. Следуйте шагам мастера. По умолчанию программа устанавливается в `%LOCALAPPDATA%\Programs\MediaConverter`; можно выбрать другую папку. В конце установки меню регистрируется автоматически.

Проверить скачанный файл перед запуском можно так (PowerShell):

```powershell
Get-FileHash "$env:USERPROFILE\Downloads\MediaConverterSetup-0.1.0.exe" -Algorithm SHA256
```

Ожидаемый SHA-256 для версии 0.1.0: `7bc7222dc14e3f585736b4f05c7b4ac2b3b09fd5ab5fdcf365a73e64f85bc9af`.

## Как пользоваться

1. Откройте папку с файлом, который нужно конвертировать.
2. Нажмите на файл правой кнопкой мыши:
   - **Windows 11:** «Показать дополнительные параметры» → «Конвертировать» (или выделите файл и нажмите `Shift+F10` → «Конвертировать»).
   - **Windows 10:** сразу «Конвертировать».
3. В подменю:
   - выберите нужный формат (например, `JPG`, `PNG`, `MP4`, `MP3`) — начнётся быстрая конвертация с качеством «Среднее»;
   - или выберите **«С настройками…»**, чтобы указать формат, качество, разрешение видео, параметры GIF и звуковую дорожку. Окно открывается сразу: сначала показывается стадия «Подготовка…» (файлы читаются параллельно), затем — диалог настроек; подготовку можно отменить кнопкой «Отмена» или закрытием окна.

Результат сохраняется рядом с исходным файлом. Исходник не изменяется, существующие файлы не перезаписываются: при совпадении имени добавляется ` (1)`, ` (2)` и т. д.

Несколько изображений (кроме GIF) или аудиофайлов конвертируются параллельно — одновременно выполняется до 4 заданий (не больше числа ядер процессора). Видео и GIF обрабатываются по одному, чтобы не перегружать диск и процессор.

Уровень качества влияет и на скорость кодирования: «Низкое» кодирует быстрее, «Среднее» используется по умолчанию, «Высокое» — медленнее и качественнее. Для PNG без потерь меняется только степень сжатия (время и размер файла).

При первом запуске после установки встроенный движок проверяется полностью; повторные запуски используют сохранённую проверку и не тратят на неё несколько секунд.

> **Windows 11:** поддерживается только классическое контекстное меню («Показать дополнительные параметры» / `Shift+F10`). В новом компактном меню Windows 11 пунктов MediaConverter нет — это ограничение Windows, а не ошибка установки.  
> Отдельного главного окна у программы нет: она запускается из контекстного меню.

### Что можно конвертировать

- **Изображения:** JPG/JPEG/JFIF, PNG, WEBP, BMP, GIF, TIF/TIFF, TGA, ICO.
- **Видео:** MP4/M4V, MOV, MKV, WEBM, AVI, WMV, FLV, MPG/MPEG, TS/MTS/M2TS, 3GP, OGV.
- **Аудио:** MP3, WAV, FLAC, M4A/AAC, OGG/OGA, OPUS, WMA, AIF/AIFF, MKA, AC3.
- **Целевые форматы:** JPG, PNG, WEBP, BMP, GIF, MP4, MKV, WEBM, AVI, MP3, WAV, FLAC, M4A, OGG. Полная матрица совместимости — в [`SPECIFICATION.md`](SPECIFICATION.md), §3.1–3.2.

При конвертации видео все аудиодорожки сохраняются: в видеофайле — внутри контейнера, при извлечении звука — отдельным файлом на дорожку (`clip (audio 1).mp3`, …). Субтитры встраиваются в MKV; при конвертации в MP4 текстовые субтитры сохраняются рядом в `<имя>-subtitles.txt`. Для GIF в настройках можно задать ширину и частоту кадров.

## Если что-то не работает

- **Меню не появилось сразу.** Нажмите `F5` в Проводнике или перезапустите Проводник. Можно также выполнить из папки установки:
  ```powershell
  MediaConverter.exe --repair
  ```
- **Windows 11, нет пункта «Конвертировать».** Убедитесь, что открыто именно «Показать дополнительные параметры» (Show more options) или `Shift+F10`.
- **Пункта нет на нестандартной системе с полностью отключённым UAC (`EnableLUA=0`).** Однократно выполните `MediaConverter.exe --repair` от имени администратора: COM-сервер дополнительно зарегистрируется в HKLM. В обычных системах с включённым UAC права администратора не нужны.
- **Пунктов нет для выделенных файлов.** Так задумано, если файлы из разных семейств (например, `.jpg` + `.png`), выбраны папки/диски или неподдерживаемые типы. Для нескольких файлов одного семейства меню есть; цель, совпадающая с исходным форматом, скрыта.
- **Ошибка конвертации или движка.** Переустановите MediaConverter или выполните `MediaConverter.exe --repair`. Журнал: `%LOCALAPPDATA%\MediaConverter\logs\app.log`.
- **Файл помечен как нечитаемый, хотя открывается в плеере.** Проверка метаданных (`ffprobe`) ограничена 30 секундами: если файл на медленном или отключившемся носителе не успел прочитаться, он помечается ошибкой, а остальные файлы пакета конвертируются. Повторите запуск после восстановления доступа к файлу.
- **FFmpeg отдельно ставить не нужно.** Используется закреплённая сборка FFmpeg 9.1 внутри установщика; внешний FFmpeg из `PATH` не подменяет её.

## Удаление

«Параметры» → «Приложения» → «Установленные приложения» → **MediaConverter** → «Удалить». Можно также запустить `%LOCALAPPDATA%\Programs\MediaConverter\unins000.exe`. Удаляются файлы программы, ключи меню и COM в реестре, журналы и `engine-info.json`. Другой установленный в системе FFmpeg не затрагивается.

## Командная строка

Для опытных пользователей доступны CLI-режимы:

```powershell
MediaConverter.exe --fast --to jpg "photo.png"
MediaConverter.exe --settings "video.mp4"
MediaConverter.exe --no-ui --fast --to mp3 "video.mp4"
MediaConverter.exe --version
MediaConverter.exe --repair
MediaConverter.exe --uninstall
```

`--paths-file <файл>` передаёт список путей (UTF-8, по одному в строке) для `--fast` или `--settings`. Остальные параметры, коды выхода и правила — в [`SPECIFICATION.md`](SPECIFICATION.md), §4.4–5.5.

## Для разработчиков

Нужны Rust с GNU-тулчейном `stable-x86_64-pc-windows-gnu` и [Inno Setup 6.3+](https://jrsoftware.org/isinfo.php) для установщика.

```cmd
env-gnu.cmd
cargo test --workspace
cargo build --release --workspace
```

Если путь к репозиторию содержит не-ASCII символы, задайте ASCII-каталог сборки, например `set CARGO_TARGET_DIR=%TEMP%\mc-target-verify`. Готовые `MediaConverter.exe` и `MediaConverterShell.dll` появятся в `%CARGO_TARGET_DIR%\x86_64-pc-windows-gnu\release\`.

Структура репозитория:

```
MediaConverter/
├─ README.md                 # эта инструкция
├─ crates/                   # исходный код Rust (mc-core, mc-win, mc-ui, mc-shell, mc-app)
├─ installer/
│  ├─ MediaConverter.iss     # скрипт Inno Setup
│  ├─ README.txt             # краткая инструкция, которая кладётся в {app}
│  └─ build-installer.ps1    # проверка версии/хешей и сборка установщика
├─ licenses/                 # OFL.txt, FFmpeg-GPL-3.0.txt, THIRD-PARTY.md
├─ assets/fonts/             # шрифт PT Sans (встраивается в exe)
├─ engine.lock.json          # закреплённый FFmpeg 9.1: версия, SHA-256, проверки
├─ LICENSE-MIT, LICENSE-APACHE
├─ SPECIFICATION.md          # полная спецификация поведения и требований
├─ agent.md                  # памятка для агентов/разработчиков
├─ app/                      # локальная staging-папка релиза (не в git)
├─ vendor/ffmpeg/            # локальные бинарники FFmpeg (не в git)
└─ dist/                     # собранный установщик и SHA256SUMS.txt (не в git)
```

Сборка установщика:

1. Подготовьте `app\`: положите туда собранные `MediaConverter.exe`, `MediaConverterShell.dll`, `engine.lock.json` и `engine\ffmpeg.exe`, `engine\ffprobe.exe` (бинарники движка в git не хранятся; версия и SHA-256 зафиксированы в `engine.lock.json`).
2. Выполните:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\installer\build-installer.ps1
   ```
   Скрипт проверит, что `app\MediaConverter.exe --version` совпадает с версией из `Cargo.toml`, сверит SHA-256 движка с `engine.lock.json` и соберёт `dist\MediaConverterSetup-0.1.0.exe` + `dist\SHA256SUMS.txt`. Версия установщика берётся из `Cargo.toml` и подставляется в `AppVersion`/`OutputBaseFilename` Inno Setup.

Установщик per-user: `PrivilegesRequired=lowest`, каталог по умолчанию `{localappdata}\Programs\MediaConverter`, после копирования файлов вызывает `MediaConverter.exe --install --app-dir "{app}"` (полная проверка движка, запись 39 ключей меню в HKCU, COM CLSID в HKCU и best-effort HKLM-фолбэк при наличии прав). При удалении вызывается `--uninstall`; если exe уже нет, резервный Pascal-код удаляет собственные ключи меню/CLSID. Подробности — в [`SPECIFICATION.md`](SPECIFICATION.md), §7.

## Лицензии

- Собственный код MediaConverter — **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`).
- Встроенный FFmpeg 9.1 (`engine\ffmpeg.exe`, `engine\ffprobe.exe`) — **GPL-3.0-or-later**, исходный код: <https://github.com/FFmpeg/FFmpeg/commit/74e4393595>, сборка: <https://www.gyan.dev/ffmpeg/builds/>. Текст лицензии — `licenses/FFmpeg-GPL-3.0.txt`.
- Шрифт PT Sans — **SIL OFL 1.1** (`licenses/OFL.txt`).
- Сторонние Rust-крейты — список с лицензиями и ссылками в `licenses/THIRD-PARTY.md`.

Все перечисленные файлы лицензий входят в установщик в папку `licenses\`.
