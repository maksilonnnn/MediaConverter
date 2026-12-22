# MediaConverter — памятка для агентов и разработчиков

Документ описывает состояние репозитория, проверенные команды, архитектуру и подводные камни. Авторитетное описание поведения — `SPECIFICATION.md`; пользовательская документация — `README.md`. При расхождении кода и спецификации исправляйте код (или сначала осознанно обновите спецификацию), а не подгоняйте документацию под баг.

## Текущее состояние (проверено 2026-12-22)

- Репозиторий: `https://github.com/maksilonnnn/MediaConverter`, ветка `main`. Исходная точка до текущих правок — коммит `50ce63e`.
- Тесты: `cargo test --workspace` — **158 passed, 0 failed** (mc-app 24, mc-core 82, mc-shell 4, mc-ui 10, mc-win 38; ещё 0 doc-tests).
- Собранные release-бинарники синхронизированы: `app\` и `%LOCALAPPDATA%\MediaConverter\` содержат одинаковые по SHA-256 `MediaConverter.exe`, `MediaConverterShell.dll`, `engine\ffmpeg.exe`, `engine\ffprobe.exe`, `engine.lock.json`.
- Нативные проверки против установленной DLL: `%TEMP%\ComHarness.exe` — `ALL PASS`.
- E2E против установленного приложения (PowerShell-скрипт `%TEMP%\mc-e2e-run.ps1`): **170 проверок, 0 ошибок**.
- **Не проверено вручную:** открытие классического контекстного меню Проводника пользователем на рабочем столе (нужен клик/подтверждение пользователя в «Показать дополнительные параметры» / Shift+F10 после перезапуска или F5 Проводника). Не утверждайте, что меню проверено глазами, пока это не сделано.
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
4. При необходимости выполнить `MediaConverter.exe --repair` из `%LOCALAPPDATA%\MediaConverter` (перерегистрирует 39 расширений и COM-сервер по текущему каталогу, проверит движок).
5. Перезапустить/обновить Проводник и перепроверить хеши `app\` vs `%LOCALAPPDATA%\MediaConverter\`.

Если менялись только `#[cfg(test)]`-блоки, документация или `.gitignore`, release-бинарники не меняются; всё равно убедитесь, что `app\` и `%LOCALAPPDATA%\MediaConverter\` совпадают по хешам.

### Особенности окружения

- PowerShell 5.1 выводит кириллицу в консоль в DOS-кодировке. Для читаемого вывода: `[Console]::OutputEncoding=[Text.Encoding]::UTF8` и `-Encoding UTF8` у `Get-Content`; надёжнее перенаправлять вывод в UTF-8-файл.
- `csc.exe` для C#-харнесса: `C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe`.
- Временные скрипты/фикстуры/логи проверок лежат в `%TEMP%` (`ComHarness.cs`, `ComHarness.exe`, `mc-e2e-run.ps1`, `mc-e2e\`, `mc-e2e-work\`, `mc-cargo-test.txt`). Они не в репозитории и могут быть потеряны при очистке `%TEMP%`; при необходимости воссоздайте их или перенесите в репозиторий осознанно.
- В C#-харнессе `CoInitializeEx` может вернуть `0x80010106` (`RPC_E_CHANGED_MODE`), если поток уже инициализирован; COM-вызовы при этом работают.
- `assets/fonts/` (PT Sans + `OFL.txt`) теперь **отслеживается git** (раньше ошибочно игнорировался); файл шрифта встраивается в exe через `include_bytes!`, без него свежий клон не соберётся.
- `app/`, `vendor/ffmpeg/`, `target/`, `_cargo/` — локальные, в git не входят (`.gitignore`). `vendor/ffmpeg/` нужен для ручной сборки/установки движка и E2E; в чистом клоне его нет.

## Архитектура

- `mc-core`: таблица форматов (`formats.rs`, 39 расширений = 11 изображений + 15 видео + 13 аудио), i18n (`ru`/`en`, ключи с плюрализацией), `probe` (ffprobe JSON), `plan` (планирование пакета, аудиодорожки, разрешение, GIF), `args` (аргументы FFmpeg), `naming` (коллизии, ` (audio N)`), `subtitles` (извлечение текстовых субтитров в `<имя>-subtitles.txt`), `progress`, `engine` (lock-файл, SHA-256, проверка возможностей, `engine-info.json`), `queue` (последовательный batch, job objects, отмена), `paths` (расширенные пути, `FsOps`), `error` (классификация stderr и локализация причин).
- `mc-app`: точка входа, CLI (clap, `OsString`), сценарий конвертации/валидации, служебные команды `--install/--uninstall/--repair`, логгер `%LOCALAPPDATA%\MediaConverter\logs\app.log`.
- `mc-ui`: egui/eframe — окно прогресса и диалог «С настройками…».
- `mc-win`: реестр (`registry.rs`), COM-обработчик (`com_handler.rs` + модель меню `menu.rs`), процессы/job objects (`process.rs`), Win32-пути/Shell (`shell.rs`), локаль (`locale.rs`).
- `mc-shell`: `MediaConverterShell.dll`, экспортирует `DllGetClassObject`, `DllCanUnloadNow`; реализация COM-объекта живёт в `mc-win::com_handler`.

### Контекстное меню (план B, COM `IExplorerCommand`)

- CLSID: `{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}`.
- Регистрация только в `HKCU\Software\Classes`:
  - `SystemFileAssociations\.<ext>\shell\MediaConverter`: `MUIVerb` = «Конвертировать» / «Convert», `ExplorerCommandHandler` = CLSID, `MultiSelectModel` = `Player`;
  - `CLSID\{...}\InprocServer32`: путь к `MediaConverterShell.dll` (default), `ThreadingModel=Apartment`.
- Корневой объект отдаёт 16 подкоманд: 14 целевых форматов (`TargetFormat::ALL`), разделитель и «С настройками…» (`menu.settings`). `GetState` корня скрывает весь пункт для неподходящего/смешанного выбора; `GetState` подкоманд скрывает несовместимые форматы и формат, совпадающий с алиас-семьёй источника. Для `.png` видимы JPG/WEBP/BMP; для `.jpg` — PNG/WEBP/BMP; для `.mp4` — MKV/WEBM/AVI/GIF/MP3; для `.mp3` — WAV/FLAC/M4A/OGG.
- Несколько файлов: меню показывается только если все файлы поддерживаются и принадлежат одной алиас-семье; иначе корень скрыт (`ECS_HIDDEN`). Папки/диски/неподдерживаемые файлы скрывают корень.
- `Invoke` запускает `MediaConverter.exe` из каталога, содержащего DLL (не из произвольного места), с `--fast --to <fmt>` или `--settings`. Если командная строка близка к лимиту Win32, корень пишет временный `--paths-file` (UTF-8 без BOM) и передаёт его; пути с CR/LF через `--paths-file` не передаются.
- Настройки в реестр пишутся при `--install`/`--repair`; путь к DLL берётся из `install_dir\MediaConverterShell.dll`. Если DLL нет, `--install` пишет предупреждение в лог, но не завершается ошибкой — проверяйте наличие DLL.

### Важные COM-подводные камни (уже исправлены, не сломать)

- `IEnumExplorerCommand::Next` получает **неинициализированные** выходные слоты. Нельзя делать `*puicommand.add(i) = Some(cmd)` (это читает/дропает мусор из памяти); нужно `std::ptr::write(puicommand.add(i), Some(cmd))`.
- При `puicommand == null && celt > 0` вернуть `E_POINTER`, записать `*pceltfetched = 0`, не менять позицию. При исчерпании — `S_FALSE`, `fetched = 0`, чужие слоты не трогать. `S_OK` только если `fetched == celt`.
- `GetTitle` разделителя не должен возвращать `S_OK` + null-указатель: нужно вернуть аллокацию `CoTaskMemAlloc` с пустой UTF-16-строкой (`\0`). Все строки COM выделяются через `CoTaskMemAlloc` и освобождаются вызывающим через `CoTaskMemFree`.
- `LIVE_OBJECTS` (в `mc-win::com_handler`) — процессно-глобальный счётчик для `DllCanUnloadNow`. Тесты, создающие COM-объекты и проверяющие счётчик, должны держать `COUNTER_TEST_LOCK` (мьютекс в `com_handler::tests`), иначе параллельные тесты дают ложные падения. В `mc-shell::tests` свой `COUNTER_TEST_LOCK` для своих счётчиков (`FACTORY_OBJECTS`, `SERVER_LOCKS`); это отдельный тестовый бинарник.

### Ошибки и локализация

- Коды выхода (спецификация §4.4): `0` успех/служебные команды/`--version`/`--help`/без аргументов; `1` внутренняя ошибка или ошибка ФС/реестра в служебных командах; `2` ошибка аргументов CLI; `3` ошибка входных данных; `4` движок отсутствует/повреждён; `5` пакет завершён с ошибкой хотя бы одного задания; `6` отмена пользователем.
- `--paths-file`: UTF-8, BOM допускается, по одному пути в строке, пустые строки игнорируются, CRLF обрабатывается; после успешного чтения файл удаляется (ошибка удаления только логируется). Допустим с `--fast` и `--settings`.
- MKV-субтитры копируются (`-c:s copy`); неподдерживаемый кодек (например `mov_text`) — ошибка задания. В `FailureKind` есть `SubtitleCodecUnsupported`, классификация по stderr: содержит `subtitle codec` и `is not supported` (case-insensitive). Ключ `reason.subtitle_codec_unsupported`: ru — «формат субтитров не поддерживается контейнером MKV», en — «subtitle format is not supported by the MKV container». Ожидаемый stderr для `subbed.mov` → MKV: `subbed.mov: формат субтитров не поддерживается контейнером MKV\n`, код 5, без выходного и временных файлов.
- MP4: субтитры не встраиваются (`-sn`); текстовые дорожки собираются в общий `<итоговое имя MP4 без расширения>-subtitles.txt` (UTF-8 с BOM, CRLF, заголовки `=== Дорожка N: ... ===`, коллизии ` (1)`), графические пропускаются с предупреждением. MKV: сайдкар не создаётся. Остальные цели: субтитры отбрасываются, сайдкар не создаётся.
- Аудио: в видеоконтейнерах сохраняются все дорожки; при извлечении звука/аудиоконвертации — отдельный файл на дорожку `<основа> (audio N).<ext>` (одна дорожка — `<основа>.<ext>`).
- `--repair` удаляет устаревшие ключи только для расширений из `registered_extensions` предыдущего `engine-info.json`. Если в реестре остались старые ключи, не записанные в `engine-info.json` (например, найденный ранее `.paint`), автоматически они не удаляются — удаляйте вручную/идемпотентно проверяйте.
- Логи: `%LOCALAPPDATA%\MediaConverter\logs\app.log`, UTF-8 без BOM, `время (ISO 8601 локальное с offset) | УРОВЕНЬ | модуль | сообщение`, ротация при >2 МБ до `app.log.1..3` под мьютексом `Local\MediaConverter.Log`; занятость мьютекса не должна ронять запись.

## Что проверяют имеющиеся проверки

- Unit/integration Rust-тесты (158): таблица форматов/семейства/алиасы, i18n и плюрализация, классификация ошибок FFmpeg, COM-титулы/флаги/перечисление/указатели, реестр (mock), CLI-парсинг/валидация, логика очереди/движка/субтитров/именования и т. п. Все тесты должны реально проверять поведение; пустые/no-op тесты и `assert!(true)` не допускаются.
- `%TEMP%\ComHarness.exe` (нативный C# против установленной `MediaConverterShell.dll`): 16 подкоманд, порядок и заголовки, флаги разделителя/корня, скрытие текущего формата и несовместимых типов, `Reset`/`Skip`/`Clone`, `S_FALSE` при исчерпании, `E_POINTER` при null-буфере, освобождение ссылок.
- E2E `%TEMP%\mc-e2e-run.ps1`: использует установленный `%LOCALAPPDATA%\MediaConverter\MediaConverter.exe` и его движок; синтетические фикстуры в `%TEMP%\mc-e2e`, рабочая папка `%TEMP%\mc-e2e-work` пересоздаётся. Покрывает PNG→JPG с кириллическим именем без изменения исходника и без временных файлов; видео с двумя аудиодорожками → `two_audio (audio 1).mp3` + `(audio 2).mp3`; одну дорожку → `plain.mp3`; видео → MP4/MKV/WEBM/AVI с сохранением дорожек/языков; `mov_text` → MKV (exit 5, точный локализованный stderr, нет выхода/темпов); WebVTT WebM → MKV со встроенными субтитрами; MKV → MP4 с сайдкаром (BOM/CRLF/содержимое/главы/без встроенных субтитров); `mov_text` → MP4; коллизии имён; CLI-коды 2/3 и сообщения; `--version`/`--help`; `--paths-file` (BOM, пустые строки, удаление файла); запись в лог без BOM/NUL, stderr FFmpeg, код 5 и пути сайдкаров.
- Проверка кодов возврата и вывода CLI в PowerShell: помните, что `$LASTEXITCODE` нужно снимать сразу после запуска exe, а вывод с кириллицей — в UTF-8-файл.

## Чек-лист изменений

1. Прочитать релевантный раздел `SPECIFICATION.md`; не менять поведение вне scope.
2. Внести код и осмысленные регрессионные тесты; не добавлять заглушки/тавтологии.
3. Запустить `cargo test --workspace` (с ASCII `CARGO_TARGET_DIR`) и добиться 0 failed.
4. Если менялись не-тестовые исходники — пересобрать release, синхронизировать `app\` и `%LOCALAPPDATA%\MediaConverter\`, перезапустить/обновить Проводник при необходимости, повторить COM- и E2E-проверки.
5. Обновить `README.md` при изменении пользовательского поведения и эту памятку при изменении процесса/архитектуры.
6. Проверить `git status` (не коммитить `app/`, `vendor/`, `target/`, временные логи и скрипты), сделать коммит и при необходимости `git push origin main`. Не заявлять о ручной проверке Проводника/Windows 10/установщика, если она реально не выполнялась.
