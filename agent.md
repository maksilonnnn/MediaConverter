# MediaConverter — памятка для агентов и разработчиков

Документ описывает состояние репозитория, проверенные команды, архитектуру и подводные камни. Авторитетное описание поведения — `SPECIFICATION.md`; пользовательская документация — `README.md`. При расхождении кода и спецификации исправляйте код (или сначала осознанно обновите спецификацию), а не подгоняйте документацию под баг.

## Текущее состояние (проверено 2026-12-23)

- Репозиторий: `https://github.com/maksilonnnn/MediaConverter`, ветка `main`.
- Тесты: `cargo test --workspace` — **161 passed, 0 failed** (mc-app 24, mc-core 82, mc-shell 3, mc-ui 10, mc-win 42; ещё 0 doc-tests).
- Собранные release-бинарники синхронизированы: `app\` и `%LOCALAPPDATA%\MediaConverter\` содержат одинаковые по SHA-256 `MediaConverter.exe`, `MediaConverterShell.dll`, `engine\ffmpeg.exe`, `engine\ffprobe.exe`, `engine.lock.json`.
- Нативная проверка против установленной DLL (`%TEMP%\ClassicProbe.exe`): прямой COM + shell-путь через `IShellFolder::GetUIObjectOf` — **TOTAL PASS=81 FAIL=0** (`all`), отдельный `shellone` для `.jpg` — 6/6 PASS. Покрыты `IContextMenu`/`IShellExtInit`, `GetCommandString`, `InvokeCommand` (PNG→JPG и настройки), одно расширение, пары одной семьи, смешанные семьи, папки и неподдерживаемые файлы.
- На этой машине (Windows 11 build 26100, `EnableLUA=0`, процесс с правами администратора) после `--repair` зарегистрированы 39 ключей `HKCU\...\shellex\ContextMenuHandlers\MediaConverter`, `CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}\InprocServer32` в HKCU и необязательный HKLM-фолбэк того же `CLSID`. Без HKLM-фолбэка на машине с выключенным UAC COM игнорирует per-user `CLSID`, и shell-путь не находит обработчик.
- E2E-скрипт `%TEMP%\mc-e2e-run.ps1` ранее проходил **170 проверок, 0 ошибок**; после последних правок COM-обработчика и реестра он не перезапускался.
- **Не проверено вручную:** визуальное открытие классического контекстного меню Проводника пользователем на рабочем столе (нужен клик/подтверждение пользователя в «Показать дополнительные параметры» / `Shift+F10` после перезапуска или `F5` Проводника). Не утверждайте, что меню проверено глазами, пока это не сделано.
- **Не проверено:** Windows 10 22H2 (текущая среда — Windows 11 build 26100); сборка/проверка установщика Inno Setup (скрипта `installer\MediaConverter.iss` в репозитории пока нет).
- Windows 11: современное меню (новый контекстный список) не поддерживается by design (спецификация §1.3, §5.4). Проверять нужно только классическое меню «Показать дополнительные параметры» (Show more options) / `Shift+F10`.

## Сборка и тесты

Целевой триплет закреплён в `.cargo/config.toml`: `x86_64-pc-windows-gnu`. Нужен тулчейн Rust `stable-x86_64-pc-windows-gnu`; линкер берётся из `self-contained` (см. `env-gnu.cmd`, путь строится от `%USERPROFILE%`).

Важно: **не собирайте с `target` внутри пути с не-ASCII символами** (рабочий каталог `...\Desktop\жееесть`): GNU `ld`/gcc падает с `cannot find ...target\debug\build\...`. Задавайте ASCII-каталог сборки, например `%TEMP%\mc-target-verify`.

PowerShell:

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "$env:USERPROFILE/.rustup/toolchains/stable-x86_64-pc-windows-gnu/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained/x86_64-w64-mingw32-gcc.exe"
$env:CARGO_TARGET_DIR = "$env:TEMP\mc-target-verify"
cargo test --workspace
cargo build --release --workspace
```

`cmd`: `call env-gnu.cmd`, затем задать `CARGO_TARGET_DIR` и вызвать cargo.

Артефакты release: `%CARGO_TARGET_DIR%\x86_64-pc-windows-gnu\release\MediaConverter.exe` и `MediaConverterShell.dll`. После изменения **не тестового** кода:

1. Пересобрать release.
2. Скопировать новые `MediaConverter.exe` и `MediaConverterShell.dll` в `app\` (там же лежат `engine.lock.json` и `engine\`, но `app\` в git не входит).
3. Скопировать их же в `%LOCALAPPDATA%\MediaConverter\` (не заменяя `engine-info.json`/логи без необходимости).
4. При необходимости выполнить `MediaConverter.exe --repair` из `%LOCALAPPDATA%\MediaConverter` (перерегистрирует 39 `shellex\ContextMenuHandlers`, `CLSID` в HKCU и, при наличии прав, HKLM-фолбэк, проверит движок).
5. Перезапустить/обновить Проводник и перепроверить хеши `app\` vs `%LOCALAPPDATA%\MediaConverter\`.
6. Повторить COM-/shell-проверку (`%TEMP%\ClassicProbe.exe all` и `shellone`) и, если нужно, E2E.

Если менялись только `#[cfg(test)]`-блоки, документация или `.gitignore`, release-бинарники не меняются; всё равно убедитесь, что `app\` и `%LOCALAPPDATA%\MediaConverter\` совпадают по хешам.

### Особенности окружения

- PowerShell 5.1 выводит кириллицу в консоль в DOS-кодировке. Для читаемого вывода: `[Console]::OutputEncoding=[Text.Encoding]::UTF8` и `-Encoding UTF8` у `Get-Content`; надёжнее перенаправлять вывод в UTF-8-файл.
- `$LASTEXITCODE` снимайте сразу после запуска exe/cmd, до других команд.
- `csc.exe` для C#-харнесса: `C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe`.
- Временные скрипты/харнессы/фикстуры проверок лежат в `%TEMP%` (`ClassicProbe.cs`, `ClassicProbe.exe`, `probe_one.jpg`, `mc-e2e-run.ps1`, `mc-e2e\`, `mc-e2e-work\`). Они не в репозитории и могут быть удалены при очистке `%TEMP%`; при необходимости воссоздайте их или перенесите в репозиторий осознанно.
- В C#-харнессе `CoInitializeEx` может вернуть `0x80010106` (`RPC_E_CHANGED_MODE`), если поток уже инициализирован; COM-вызовы при этом работают.
- `assets/fonts/` (PT Sans + `OFL.txt`) **отслеживается git**; файл шрифта встраивается в exe через `include_bytes!`, без него свежий клон не соберётся.
- `app/`, `vendor/ffmpeg/`, `target/`, `_cargo/` — локальные, в git не входят (`.gitignore`). `vendor/ffmpeg/` нужен для ручной сборки/установки движка и E2E; в чистом клоне его нет.

## Архитектура

- `mc-core`: таблица форматов (`formats.rs`, 39 расширений = 11 изображений + 15 видео + 13 аудио), i18n (`ru`/`en`, ключи с плюрализацией), `probe` (ffprobe JSON), `plan` (планирование пакета, аудиодорожки, разрешение, GIF), `args` (аргументы FFmpeg), `naming` (коллизии, ` (audio N)`), `subtitles` (извлечение текстовых субтитров в `<имя>-subtitles.txt`), `progress`, `engine` (lock-файл, SHA-256, проверка возможностей, `engine-info.json`), `queue` (последовательный batch, job objects, отмена), `paths` (расширенные пути, `FsOps`), `error` (классификация stderr и локализация причин).
- `mc-app`: точка входа, CLI (clap, `OsString`), сценарий конвертации/валидации, служебные команды `--install/--uninstall/--repair`, логгер `%LOCALAPPDATA%\MediaConverter\logs\app.log`.
- `mc-ui`: egui/eframe — окно прогресса и диалог «С настройками…».
- `mc-win`: реестр (`registry.rs`, HKCU + необязательный HKLM-фолбэк), классический COM-обработчик (`com_handler.rs`) и модель меню (`menu.rs`), процессы/job objects (`process.rs`), Win32-пути/Shell (`shell.rs`), локаль (`locale.rs`).
- `mc-shell`: `MediaConverterShell.dll`, экспортирует `DllGetClassObject`, `DllCanUnloadNow`; реализация COM-объекта живёт в `mc-win::com_handler`.

### Контекстное меню (классический COM `IContextMenu`/`IShellExtInit`)

- CLSID: `{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}`.
- Основная регистрация в `HKCU\Software\Classes`:
  - `SystemFileAssociations\.<ext>\shellex\ContextMenuHandlers\MediaConverter` (значение по умолчанию = CLSID) для всех 39 расширений;
  - `CLSID\{...}\InprocServer32`: путь к `MediaConverterShell.dll` (default), `ThreadingModel=Apartment`.
- Необязательный фолбэк при наличии прав администратора: тот же `CLSID\{...}\InprocServer32` создаётся/удаляется best-effort в `HKLM\Software\Classes` (только собственное поддерево CLSID). Ошибка доступа (`ERROR_ACCESS_DENIED`) или иная ошибка HKLM логируется и не срывает установку/удаление. Нужен для систем с выключенным UAC (`EnableLUA=0`): там все процессы работают с высоким уровнем целостности, и COM игнорирует per-user `HKCU\Software\Classes\CLSID`.
- Legacy-ключи `HKCU\Software\Classes\SystemFileAssociations\.<ext>\shell\MediaConverter` (старые статические каскады и `IExplorerCommand`-сборки) удаляются при `--install`/`--repair`/`--uninstall`; `MUIVerb`, `SubCommands`, `ExplorerCommandHandler`, `MultiSelectModel`, дочерние `01_fmt_*`/`zz_settings` не создаются.
- Обработчик:
  - `IShellExtInit::Initialize` получает выбранные пути через `CF_HDROP` (`IDataObject::GetData`, `DragQueryFileW`, `ReleaseStgMedium`); папки/не-файлы сбрасывают выбор;
  - `IContextMenu::QueryContextMenu` синхронно проверяет все пути; при пустом/смешанном/неподдерживаемом выборе возвращает `S_OK` с нулём пунктов; иначе создаёт popup-подменю «Конвертировать»/«Convert» с допустимыми целями в каноническом порядке (цель совпадающей алиас-семьи скрыта), разделителем и «С настройками…»/«With settings…»; возвращает `HRESULT` с числом использованных ID (смещение 0 — корневой popup);
  - `InvokeCommand` принимает только целочисленные смещения (`MAKEINTRESOURCE`), повторно проверяет выбор и запускает `MediaConverter.exe` из каталога DLL (не из произвольного места) с `--fast --to <fmt>` или `--settings`; при длинной командной строке пишет временный `--paths-file` (UTF-8 без BOM);
  - `GetCommandString` поддерживает `GCS_VERBW`/`GCS_HELPTEXTW`/`GCS_VALIDATEW`, ANSI-варианты возвращают `E_NOTIMPL`.
- Для `.png` видны JPG/WEBP/BMP; для `.jpg` — PNG/WEBP/BMP; для `.mp4` — MKV/WEBM/AVI/GIF/MP3; для `.mp3` — WAV/FLAC/M4A/OGG.
- Несколько файлов: меню показывается только если все файлы поддерживаются и принадлежат одной алиас-семье; иначе пунктов нет. Папки/диски/неподдерживаемые файлы скрывают меню.
- `mc-shell` отдаёт `IClassFactory` только для своего CLSID, запрещает агрегирование, а `DllCanUnloadNow` возвращает `S_OK`, только когда нет живых объектов, фабрик и `LockServer`.

### Важные COM-подводные камни (уже исправлены, не сломать)

- `LIVE_OBJECTS` (в `mc-win::com_handler`) — процессно-глобальный счётчик для `DllCanUnloadNow`. Тесты, создающие COM-объекты и проверяющие счётчик, должны держать `COUNTER_TEST_LOCK` (мьютекс в `com_handler::tests`), иначе параллельные тесты дают ложные падения. В `mc-shell::tests` свой `COUNTER_TEST_LOCK` для счётчиков `FACTORY_OBJECTS`/`SERVER_LOCKS`; это отдельный тестовый бинарник.
- `CF_HDROP`/`STGMEDIUM` освобождать через `ReleaseStgMedium`; нулевые/битые длины `DragQueryFileW` не должны паниковать.
- `QueryContextMenu` при null `HMENU` возвращает `E_INVALIDARG`; при неудачном или пустом выборе — `S_OK`, ничего не добавляя. `InvokeCommand` не должен запускать процесс при неверном смещении/изменившемся выборе.
- Возвращаемое значение `QueryContextMenu` — не просто `S_OK`, а `HRESULT` с количеством использованных командных ID; смещение 0 зарезервировано под корневой popup-пункт.
- `is_shell_handler_registered` проверяет не только наличие 39 ключей `shellex\ContextMenuHandlers`, но и путь к DLL, `ThreadingModel=Apartment` и совпадение CLSID во всех ключах; HKLM-фолбэк не является обязательным условием успешной установки.
- На машине с выключенным UAC запуск `--install`/`--repair` без прав администратора создаёт только HKCU-регистрацию; для проверки shell-пути в такой среде нужен HKLM-фолбэк (запуск с правами администратора). В обычной среде с включённым UAC достаточно HKCU.

### Ошибки и локализация

- Коды выхода (спецификация §4.4): `0` успех/служебные команды/`--version`/`--help`/без аргументов; `1` внутренняя ошибка или ошибка ФС/реестра в служебных командах; `2` ошибка аргументов CLI; `3` ошибка входных данных; `4` движок отсутствует/повреждён; `5` пакет завершён с ошибкой хотя бы одного задания; `6` отмена пользователем.
- `--paths-file`: UTF-8, BOM допускается, по одному пути в строке, пустые строки игнорируются, CRLF обрабатывается; после успешного чтения файл удаляется (ошибка удаления только логируется). Допустим с `--fast` и `--settings`.
- MKV-субтитры копируются (`-c:s copy`); неподдерживаемый кодек (например `mov_text`) — ошибка задания. В `FailureKind` есть `SubtitleCodecUnsupported`, классификация по stderr: содержит `subtitle codec` и `is not supported` (case-insensitive). Ключ `reason.subtitle_codec_unsupported`: ru — «формат субтитров не поддерживается контейнером MKV», en — «subtitle format is not supported by the MKV container». Ожидаемый stderr для `subbed.mov` → MKV: `subbed.mov: формат субтитров не поддерживается контейнером MKV\n`, код 5, без выходного и временных файлов.
- MP4: субтитры не встраиваются (`-sn`); текстовые дорожки собираются в общий `<итоговое имя MP4 без расширения>-subtitles.txt` (UTF-8 с BOM, CRLF, заголовки `=== Дорожка N: ... ===`, коллизии ` (1)`), графические пропускаются с предупреждением. MKV: сайдкар не создаётся. Остальные цели: субтитры отбрасываются, сайдкар не создаётся.
- Аудио: в видеоконтейнерах сохраняются все дорожки; при извлечении звука/аудиоконвертации — отдельный файл на дорожку `<основа> (audio N).<ext>` (одна дорожка — `<основа>.<ext>`).
- `--repair` удаляет устаревшие ключи только для расширений из `registered_extensions` предыдущего `engine-info.json`. Если в реестре остались старые ключи, не записанные в `engine-info.json`, автоматически они не удаляются — удаляйте вручную/идемпотентно проверяйте.
- Логи: `%LOCALAPPDATA%\MediaConverter\logs\app.log`, UTF-8 без BOM, `время (ISO 8601 локальное с offset) | УРОВЕНЬ | модуль | сообщение`, ротация при >2 МБ до `app.log.1..3` под мьютексом `Local\MediaConverter.Log`; занятость мьютекса не должна ронять запись.
- Заголовки и подсказки меню берутся из `mc-core::i18n` по текущему языку Windows при каждом `QueryContextMenu`/`GetCommandString`; в реестре локализованные строки не хранятся. При смене языка Windows `--repair` или следующий запуск конвертации перерегистрирует ключи.

## Что проверяют имеющиеся проверки

- Unit/integration Rust-тесты (161): таблица форматов/семейства/алиасы, i18n и плюрализация, классификация ошибок FFmpeg, COM-обработчик (выбор путей, допустимые цели, `GetCommandString`, `InvokeCommand`/`--paths-file`, счётчики объектов), реестр (mock: 39 ключей `shellex`, legacy-очистка, HKLM-фолбэк при наличии/отсутствии прав), CLI-парсинг/валидация, логика очереди/движка/субтитров/именования и т. п. Все тесты должны реально проверять поведение; пустые/no-op тесты и `assert!(true)` не допускаются.
- `%TEMP%\ClassicProbe.exe` (нативный C# против установленной `MediaConverterShell.dll`): прямой COM (`CoCreateInstance`), shell-путь (`IShellFolder::GetUIObjectOf`), построение подменю, заголовки/разделитель, скрытие при смешанных семьях/неподдерживаемых типах/папках, `GetCommandString`, `InvokeCommand` с реальным PNG→JPG и настройками, освобождение ссылок.
- E2E `%TEMP%\mc-e2e-run.ps1`: использует установленный `%LOCALAPPDATA%\MediaConverter\MediaConverter.exe` и его движок; синтетические фикстуры в `%TEMP%\mc-e2e`, рабочая папка `%TEMP%\mc-e2e-work` пересоздаётся. Покрывает PNG→JPG с кириллическим именем без изменения исходника и без временных файлов; видео с двумя аудиодорожками → `two_audio (audio 1).mp3` + `(audio 2).mp3`; одну дорожку → `plain.mp3`; видео → MP4/MKV/WEBM/AVI с сохранением дорожек/языков; `mov_text` → MKV (exit 5, точный локализованный stderr, нет выхода/темпов); WebVTT WebM → MKV со встроенными субтитрами; MKV → MP4 с сайдкаром (BOM/CRLF/содержимое/главы/без встроенных субтитров); `mov_text` → MP4; коллизии имён; CLI-коды 2/3 и сообщения; `--version`/`--help`; `--paths-file` (BOM, пустые строки, удаление файла); запись в лог без BOM/NUL, stderr FFmpeg, код 5 и пути сайдкаров.
- Проверка кодов возврата и вывода CLI в PowerShell: помните, что `$LASTEXITCODE` нужно снимать сразу после запуска exe, а вывод с кириллицей — в UTF-8-файл.

## Чек-лист изменений

1. Прочитать релевантный раздел `SPECIFICATION.md`; не менять поведение вне scope.
2. Внести код и осмысленные регрессионные тесты; не добавлять заглушки/тавтологии.
3. Запустить `cargo test --workspace` (с ASCII `CARGO_TARGET_DIR`) и добиться 0 failed.
4. Если менялись не-тестовые исходники — пересобрать release, синхронизировать `app\` и `%LOCALAPPDATA%\MediaConverter\`, выполнить `--repair`, перезапустить/обновить Проводник при необходимости, повторить COM- и E2E-проверки.
5. Обновить `README.md` при изменении пользовательского поведения и эту памятку при изменении процесса/архитектуры; при изменении требований — `SPECIFICATION.md`.
6. Проверить `git status` (не коммитить `app/`, `vendor/`, `target/`, временные логи и скрипты), сделать коммит и при необходимости `git push origin main`. Не заявлять о ручной проверке Проводника/Windows 10/установщика, если она реально не выполнялась.
