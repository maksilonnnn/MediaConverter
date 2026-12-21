# MediaConverter

Конвертер изображений, видео и аудио для Windows. Один бинарник `MediaConverter.exe` + движок FFmpeg рядом (`engine/ffmpeg.exe`, `engine/ffprobe.exe`), проверяемый по SHA-256 перед использованием.

## Возможности

- Изображения (jpg/png/webp/bmp), видео (mp4/mkv/webm/avi/gif), аудио (mp3/wav/flac/m4a/ogg/…).
- Качество (низкое/среднее/высокое), ограничение разрешения для видео, параметры GIF.
- Выбор аудиодорожки, извлечение текстовых субтитров в sidecar для MP4.
- Два режима: «Конвертировать» (быстрый) и «Конвертировать с параметрами…» (диалог настроек).
- Explorer-обработчик (`MediaConverterShell.dll`) — пункт в контекстном меню.
- Служебные команды: `--install` / `--uninstall` / `--repair`.

## Требования

- Windows x86_64.
- Для установки меню права администратора не нужны (HKCU).
- FFmpeg отдельно ставить не нужно — идёт в комплекте.

## Сборка

```cmd
env-gnu.cmd
cargo build --workspace
```

Нужен GNU-тулчейн `stable-x86_64-pc-windows-gnu`; линкер/dlltool берутся из `self-contained` (см. `env-gnu.cmd`).

## Установка

1. Положи `MediaConverter.exe` и `MediaConverterShell.dll` в каталог **без не-ASCII символов и пробелов** (например `C:\Users\<you>\AppData\Local\MediaConverter\`). Путь с кириллицей ломает загрузку COM-обработчика в Explorer.
2. Запусти один раз из этого каталога:

```cmd
MediaConverter.exe --install
```

Что произойдёт: проверка exe/DLL/движка, полная SHA-256 верификация, запись `%LOCALAPPDATA%\MediaConverter\engine-info.json` (`first_launch_pending=true`), создание ключей меню для 40 расширений (`MUIVerb=Конвертировать`, `ExplorerCommandHandler={7B3E4C1A-…}`, `MultiSelectModel=Player`), регистрация COM-сервера (`InprocServer32` → DLL, `ThreadingModel=Apartment`) и `SHChangeNotify`.

После этого в ПКМ появится **«Конвертировать»**. Если не видно сразу — F5 на папке; если всё ещё нет — перезапусти Explorer (или перезагрузи Windows), т.к. кэш меню живёт дольше процесса.

## Использование

- ПКМ → «Конвертировать» — окно прогресса с параметрами по умолчанию.
- ПКМ → «Конвертировать с параметрами…» — диалог настроек (формат/качество/разрешение/GIF/аудиодорожка/субтитры), потом запуск.

### CLI

```cmd
MediaConverter.exe --no-ui --fast --to mp3 "файл.mp3"
MediaConverter.exe --fast --to jpg "файл.png"
MediaConverter.exe --settings "файл.mp4"
MediaConverter.exe --paths-file <файл>
```

Правила: файлы должны существовать и поддерживаться; нельзя смешивать семейства (JPG+PNG, MP4+MKV, MP3+WAV и т.п.); целевой формат должен быть совместим с типом источника.

### Служебные команды

```cmd
MediaConverter.exe --install [--app-dir <каталог>]
MediaConverter.exe --uninstall
MediaConverter.exe --repair
MediaConverter.exe --version
MediaConverter.exe --help
```

Логи: `%LOCALAPPDATA%\MediaConverter\logs\app.log` (ISO-8601, UTF-8 без BOM, ротация до 3 поколений).

## Структура

- `crates/mc-core` — форматы, пробинг, планирование, аргументы FFmpeg, именование, субтитры, прогресс, движок, очередь.
- `crates/mc-app` — CLI, сценарий конвертации, `--install/--uninstall/--repair`, логирование.
- `crates/mc-ui` — egui/eframe: окно прогресса и диалог настроек.
- `crates/mc-win` — реестр, COM-обработчик меню, процессы, пути Windows, локаль.
- `crates/mc-shell` — DLL: `DllGetClassObject`/`DllCanUnloadNow` (Plan B).
- `vendor/ffmpeg` — не в git (см. `.gitignore`), кладётся рядом при сборке/установке.
- `engine.lock.json` — SHA-256/размеры файлов движка, обязательные кодеры/муксеры/фильтры.

## Лицензии

`LICENSE-MIT`, `LICENSE-APACHE`.