# MediaConverter

Конвертер изображений, видео и аудио для Windows 10/11 x64. Приложение per-user: установка и работа не требуют прав администратора и доступа в интернет (необязательный HKLM-фолбэк CLSID для систем с выключенным UAC создаётся только при наличии прав). В комплект входят `MediaConverter.exe`, COM-обработчик контекстного меню `MediaConverterShell.dll` и закреплённый движок FFmpeg (`engine\ffmpeg.exe`, `engine\ffprobe.exe`), целостность которого проверяется по SHA-256 из `engine.lock.json`.

## Возможности

- 39 поддерживаемых расширений (11 изображений, 15 видео, 13 аудио): изображения JPG/JPEG/JFIF, PNG, WEBP, BMP, GIF, TIF/TIFF, TGA, ICO; видео MP4/M4V, MOV, MKV, WEBM, AVI, WMV, FLV, MPG/MPEG, TS/MTS/M2TS, 3GP, OGV; аудио MP3, WAV, FLAC, M4A/AAC, OGG/OGA, OPUS, WMA, AIF/AIFF, MKA, AC3. Целевые форматы: JPG, PNG, WEBP, BMP, MP4, MKV, WEBM, AVI, GIF, MP3, WAV, FLAC, M4A, OGG. Полная матрица — в `SPECIFICATION.md` §3.1–3.2.
- Качество (низкое/среднее/высокое), ограничение разрешения для видео, параметры GIF, выбор аудиодорожки.
- Все аудиодорожки видео сохраняются: в видеоконтейнерах — внутри файла, при извлечении звука — отдельный файл на дорожку (`clip (audio 1).mp3`, …).
- Субтитры: в MKV встраиваются в контейнер без создания txt; при конвертации в MP4 текстовые субтитры сохраняются в один общий `<имя>-subtitles.txt` (UTF-8 с BOM, CRLF), графические пропускаются с предупреждением; остальные цели субтитры не сохраняют.
- Два режима в контекстном меню: быстрое преобразование в выбранный формат и «С настройками…» (диалог).
- Контекстное меню — классический COM-обработчик `IContextMenu`/`IShellExtInit` (`MediaConverterShell.dll`): ключи `shellex\ContextMenuHandlers\MediaConverter` в `HKCU` для 39 расширений, `CLSID` в `HKCU` и необязательный HKLM-фолбэк при наличии прав администратора.
- Служебные команды: `--install`, `--uninstall`, `--repair`, `--version`, `--help`.

## Требования

- Windows 10 или Windows 11 x64.
- Права администратора не нужны: меню и COM-сервер регистрируются в `HKCU`. Если в системе выключен UAC (`EnableLUA=0`), Проводник игнорирует per-user COM-регистрацию; в этом случае однократно запустите `MediaConverter.exe --install` (или `--repair`) с правами администратора — тот же `CLSID` дополнительно, best-effort, регистрируется в `HKLM` (при обычном запуске без прав этот шаг пропускается).
- Отдельно ставить FFmpeg не нужно — используется встроенная закреплённая сборка FFmpeg 9.1 (gyan.dev essentials), внешний FFmpeg из `PATH` только диагностируется и не подменяет встроенный.
- **Windows 11:** поддерживается только классическое контекстное меню — «Показать дополнительные параметры» (Show more options) или `Shift+F10`. В новом современном меню Windows 11 пунктов MediaConverter нет (см. `SPECIFICATION.md` §1.3, §5.4).

## Сборка

Нужен GNU-тулчейн Rust `stable-x86_64-pc-windows-gnu`; линкер берётся из `self-contained` (см. `env-gnu.cmd`, путь строится от `%USERPROFILE%`).

```cmd
env-gnu.cmd
cargo test --workspace
cargo build --release --workspace
```

Готовые файлы появляются в `target\x86_64-pc-windows-gnu\release\`: `MediaConverter.exe`, `MediaConverterShell.dll`. Шрифт PT Sans с кириллицей (`assets/fonts/PT_Sans-Web-Regular.ttf`, лицензия `OFL.txt`) встраивается в бинарник при сборке.

## Установка

Готового установщика Inno Setup в репозитории пока нет; используется ручная per-user установка:

1. Скопируйте `MediaConverter.exe`, `MediaConverterShell.dll`, `engine.lock.json` и каталог `engine\` (`ffmpeg.exe`, `ffprobe.exe`) в каталог установки, например `%LOCALAPPDATA%\Programs\MediaConverter\`.
2. Запустите из этого каталога:

```cmd
MediaConverter.exe --install
```

Что произойдёт: проверка движка с полной SHA-256 верификацией, запись `%LOCALAPPDATA%\MediaConverter\engine-info.json` (`first_launch_pending=true`), создание ключей `HKCU\Software\Classes\SystemFileAssociations\.<расширение>\shellex\ContextMenuHandlers\MediaConverter` для всех 39 расширений (значение по умолчанию — `{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}`), регистрация COM-сервера `HKCU\Software\Classes\CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}\InprocServer32` (путь к `MediaConverterShell.dll`, `ThreadingModel=Apartment`), а при наличии прав администратора — зеркалирование того же `CLSID` в `HKLM\Software\Classes\CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}\InprocServer32`; затем `SHChangeNotify`. Старые ключи `...\<расширение>\shell\MediaConverter` удаляются.

После установки:

- **Windows 10:** ПКМ по поддерживаемому файлу → «Конвертировать».
- **Windows 11:** ПКМ → «Показать дополнительные параметры» (Show more options) → «Конвертировать». В новом меню Windows 11 пункта нет by design.
- Если меню не появилось сразу — нажмите `F5` или перезапустите Explorer: кэш меню может жить дольше процесса.

Перерегистрация меню и полная проверка движка: `MediaConverter.exe --repair`. Удаление ключей меню и COM-сервера в `HKCU`, HKLM-фолбэка (best-effort, при наличии прав) и `engine-info.json`: `MediaConverter.exe --uninstall` (логи при этом остаются; идемпотентно).

## Использование

В подменю «Конвертировать»:

- пункт формата (например, `JPG`, `MKV`, `MP3`) — быстрая конвертация в этот формат с качеством «Среднее», открывается окно прогресса;
- `С настройками…` — диалог выбора формата, качества, разрешения, параметров GIF и аудиодорожки.

Целевой формат, совпадающий с исходным или входящий с ним в одну алиас-семью (`jpg/jpeg/jfif`, `png`, `webp`, `bmp`, `mp4/m4v`, `mkv`, `webm`, `avi`, `mp3`, `wav`, `flac`, `m4a/aac`, `ogg/oga`), в меню скрыт. Для нескольких файлов меню показывается, только если все файлы относятся к одной поддерживаемой алиас-семье; для `.jpg` + `.png`, `.mp4` + `.mkv`, неподдерживаемых файлов, папок и дисков пунктов нет.

### CLI

```cmd
MediaConverter.exe --no-ui --fast --to mp3 "файл.mp4"
MediaConverter.exe --fast --to jpg "файл.png"
MediaConverter.exe --settings "файл.mp4"
MediaConverter.exe --fast --to jpg --paths-file paths.txt
MediaConverter.exe --settings --paths-file paths.txt
```

`--paths-file` — необязательный параметр команд `--fast` и `--settings`: файл со списком путей (UTF-8, по одному в строке, BOM допускается, пустые строки игнорируются); после чтения список удаляется. `--no-ui` допустим только вместе с `--fast` (служебный режим без окна: сообщения идут в лог и stderr, если он доступен).

Правила: файлы должны существовать, быть доступны для чтения и поддерживаться; все файлы пакета — одна алиас-семья; цель должна быть совместима с типом источника и не совпадать с его алиас-семьёй. Коды выхода: `0` — успех; `1` — внутренняя ошибка/ошибка файловой системы или реестра в служебных командах; `2` — ошибка аргументов CLI; `3` — ошибка входных данных; `4` — движок отсутствует или повреждён; `5` — конвертация завершена с ошибками хотя бы одного задания; `6` — отмена пользователем.

### Служебные команды

```cmd
MediaConverter.exe --install [--app-dir <каталог>]
MediaConverter.exe --uninstall
MediaConverter.exe --repair
MediaConverter.exe --version
MediaConverter.exe --help
```

Логи: `%LOCALAPPDATA%\MediaConverter\logs\app.log` — UTF-8 без BOM, строки вида `время (ISO 8601 локальное, с offset) | уровень | модуль | сообщение`, ротация при превышении 2 МБ (до трёх поколений `app.log.1`…`app.log.3`).

## Структура

- `crates/mc-core` — форматы, i18n, `ffprobe`, планирование, аргументы FFmpeg, именование, субтитры, прогресс, движок, очередь.
- `crates/mc-app` — CLI, сценарий конвертации, `--install/--uninstall/--repair`, логирование.
- `crates/mc-ui` — egui/eframe: окно прогресса и диалог настроек.
- `crates/mc-win` — реестр, COM-обработчик меню, процессы/job objects, пути Windows, локаль.
- `crates/mc-shell` — DLL: `DllGetClassObject`/`DllCanUnloadNow` для классического COM-обработчика `IContextMenu`/`IShellExtInit` (с реализацией в `mc-win::com_handler`).
- `assets/fonts` — PT Sans и `OFL.txt` (встраивается в exe).
- `engine.lock.json` — SHA-256/размеры закреплённого FFmpeg и обязательные кодеры/муксеры/фильтры.
- `app/`, `vendor/ffmpeg/` — локальные каталоги со сборками и бинарниками движка, в git не входят (`.gitignore`).
- `SPECIFICATION.md` — авторитетная спецификация; `agent.md` — памятка для агентов/разработчиков.

## Лицензии

Собственный код — `MIT OR Apache-2.0` (`LICENSE-MIT`, `LICENSE-APACHE`). Закреплённая сборка FFmpeg — `GPL-3.0-or-later` (сведения в `engine.lock.json`; текст лицензии входит в архив FFmpeg, локально — `vendor\ffmpeg\LICENSE`). Шрифт PT Sans — SIL OFL 1.1 (`assets/fonts/OFL.txt`).
