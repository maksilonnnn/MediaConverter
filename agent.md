# MediaConverter — памятка для агентов и разработчиков

Документ описывает состояние репозитория, проверенные команды, архитектуру и подводные камни. Авторитетное описание поведения — `SPECIFICATION.md`; пользовательская документация — `README.md`. При расхождении кода и спецификации исправляйте код (или сначала осознанно обновите спецификацию), а не подгоняйте документацию под баг.

## Текущее состояние (проверено 2026-12-26)

- Репозиторий: `https://github.com/maksilonnnn/MediaConverter`, ветка `main`. Коммиты с оптимизациями (`a51c09a`…`7fc5260`) пока локальные; `origin/main` не обновлён.
- Тесты: `cargo test --workspace` — **177 passed, 0 failed** (mc-app 27, mc-core 88, mc-shell 3, mc-ui 17, mc-win 42; doc-tests 0). Покрывают, в частности, быстрый путь проверки движка, параллельный `ffprobe`/подготовку `--settings`, параллельный пул заданий и отмену с очисткой временных файлов, таймаут `ffprobe` 30 с, отображение нескольких активных заданий и футер настроек для больших пакетов/GIF/аудиодорожек. `cargo build --release --workspace`: 0 ошибок, только прежние предупреждения (`unused dependency assert_cmd`, `MediaConverterShell` snake_case).
- Собранные release-бинарники синхронизированы: `app\` и `%LOCALAPPDATA%\MediaConverter\` содержат одинаковые по SHA-256 `MediaConverter.exe` (9 231 488 байт, `7F2A16CDB92E11CF60FB53889380B14486757275408120886D4ECC1ED20C8630`), `MediaConverterShell.dll` (513 956 байт, `4585E0332F44736ED9F521E0693C2D1420C7485AE6764CCFA3B775FA408E0932`), `engine\ffmpeg.exe` (`ED8F66CB877087A96F5BBB40A2944F0E764F2AD8870D5CB647360D912E62BC07`), `engine\ffprobe.exe` (`DF0199F606FAA88E9AD192732A7C3987ACFB647663534C297772E17730611A08`), `engine.lock.json`. В `app\` и рабочей копии после `--repair` (2026-12-26) зарегистрированы 39 ключей меню и CLSID в HKCU/HKLM; `engine-info.json` указывает на `%LOCALAPPDATA%\MediaConverter\MediaConverter.exe`, `first_launch_pending=true`.
- Установщик пересобран из нового `app\`: `dist\MediaConverterSetup-0.1.0.exe` (62 596 865 байт, SHA-256 `7BC7222DC14E3F585736B4F05C7B4AC2B3B09FD5AB5FDC365A73E64F85BC9AF`) и `dist\SHA256SUMS.txt` (`installer\build-installer.ps1`, Inno Setup 6.7.3). `README.md` содержит новый SHA-256.
- GitHub Release `v0.1.0` опубликован 2026-12-25: <https://github.com/maksilonnnn/MediaConverter/releases/tag/v0.1.0>; тег `v0.1.0` указывает на `ca75512`, ассеты релиза — старый установщик (62 572 616 байт, SHA-256 `fa4575e21c52f837f065f55f8608ddf8754d01686e62c00b72f1ce3d23cfbf58`). Локально пересобранный установщик в релиз не загружался; перед публикацией/пушем нужно обновить ассеты релиза или выпустить новую версию, иначе скачанный по ссылке установщик не совпадёт с SHA-256 в `README.md`.
- Установщик проверен E2E-скриптом `%TEMP%\mc-installer-verify.ps1`: **TOTAL PASS=130 FAIL=0** (Inno `/VERYSILENT` в изолированный `%TEMP%\mc-installer-verify\app` с `/LANG=ru`). Проверены: свежая установка; SHA-256 всех установленных файлов (`MediaConverter.exe`, `MediaConverterShell.dll`, `engine.lock.json`, `engine\ffmpeg.exe`, `engine\ffprobe.exe`, `README.txt`, `licenses\*`); `--version` = `MediaConverter 0.1.0`; ARP (`DisplayName=MediaConverter 0.1.0`, `DisplayVersion=0.1.0`, `InstallLocation`, `UninstallString`, publisher); `CLSID\...\InprocServer32` в HKCU и HKLM, `ThreadingModel=Apartment`; 39 ключей `shellex\ContextMenuHandlers\MediaConverter` с нужным CLSID; `engine-info.json` после `--install` (schema, `exe_path`, 39 расширений, `first_launch_pending=true`, capabilities, SHA-256 движка); лог установки; реальная конвертация PNG→JPG установленным exe без изменения исходника и без временных файлов; `--uninstall` и удаление каталога установки, логов, `engine-info.json`, ARP-записи, ключей меню и CLSID; повторная установка поверх (in-place reinstall: одна ARP-запись, 39 ключей, `first_launch_pending=true`, лог дописывается и не очищается); удаление без `MediaConverter.exe` (Pascal-фолбэк удаляет ключи HKCU и HKLM). В `finally` скрипт восстанавливает `logs`/`engine-info.json` и исходную ARP-запись и запускает `--repair` из рабочей копии; во время теста общие HKCU/HKLM-ключи и данные `%LOCALAPPDATA%\MediaConverter` временно изменяются.
- Замеры производительности (`--no-ui --fast --to png --paths-file`, 50 JPG 1920×1080 Medium→PNG; и 1 MP4 6 с 1280×720 Medium→MKV; базовые числа сняты до оптимизаций, после — на пересозданных фикстурах того же профиля): 50 JPG→PNG — было 69 631 мс (проверка движка ~4 с с полным SHA-256, `ffprobe` ~32 с, задания ~33 с), стало 9 217 мс (`engine check took 0 ms`, `fast_cache=true`, `probing took 5537 ms for 50 files`, `batch took 3523 ms`), 50/50 PNG, исходники не изменены, временных файлов нет, `--paths-file` удалён; MP4→MKV — было 6 159 мс (проверка движка ~3 с, задание FFmpeg 1 359 мс), стало 2 147 мс (`engine check took 0 ms`, `probing took 641 ms for 1 files`, задание FFmpeg 1 330 мс), 1/1 MKV, исходник не изменён. Логи после: `%TEMP%\mc-bench\after-jpg.log.txt`, `%TEMP%\mc-bench\after-video.log.txt`; временные файлы в `%TEMP%` могут быть очищены системой.
- Рабочая копия в `%LOCALAPPDATA%\MediaConverter\` — legacy-ручная установка (не через установщик): после тестов восстановлена, `--repair` выполнен (exit 0), 39 ключей меню, CLSID в HKCU и HKLM указывают на `%LOCALAPPDATA%\MediaConverter\MediaConverterShell.dll`, `engine-info.json` с `app_version=0.1.0`, `first_launch_pending=true`, `capabilities_ok=true`, журнал на месте. Дополнительно на машине осталась старая установка через установщик в `%LOCALAPPDATA%\Programs\MediaConverter` (бинарники до оптимизаций) и её ARP-запись; E2E-скрипт сохраняет и восстанавливает эту ARP-запись.
- Нативная проверка против установленной DLL (`%TEMP%\ClassicProbe.exe`, 2026-12-23): прямой COM + shell-путь через `IShellFolder::GetUIObjectOf` — **TOTAL PASS=81 FAIL=0** (`all`), отдельный `shellone` для `.jpg` — 6/6 PASS. Покрыты `IContextMenu`/`IShellExtInit`, `GetCommandString`, `InvokeCommand` (PNG→JPG и настройки), одно расширение, пары одной семьи, смешанные семьи, папки и неподдерживаемые файлы. Исходники и бинарник `ClassicProbe` в `%TEMP%` не сохранились; после той проверки менялся только UI диалога настроек (футер кнопок), а установленная DLL с тех пор пересобрана, поэтому на финальной сборке нативная проверка не перезапускалась.
- E2E-скрипт `%TEMP%\mc-e2e-run.ps1` ранее проходил **170 проверок, 0 ошибок**; после последних правок COM-обработчика и реестра он не перезапускался.
- На этой машине (Windows 11 build 26100, `EnableLUA=0`, процесс с правами администратора) после `--repair` зарегистрированы 39 ключей `HKCU\...\shellex\ContextMenuHandlers\MediaConverter`, `CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}\InprocServer32` в HKCU и необязательный HKLM-фолбэк того же `CLSID`. Без HKLM-фолбэка на машине с выключенным UAC COM игнорирует per-user `CLSID`, и shell-путь не находит обработчик.
- **Не проверено вручную:** визуальное открытие классического контекстного меню Проводника пользователем на рабочем столе (нужен клик/подтверждение пользователя в «Показать дополнительные параметры» / `Shift+F10` после перезапуска или `F5` Проводника). Не утверждайте, что меню проверено глазами, пока это не сделано.
- **Не проверено:** Windows 10 22H2 (текущая среда — Windows 11 build 26100); интерактивный мастер установки (окна, выбор языка/каталога, сообщения об ошибках установки), реальный показ SmartScreen; установка в путь по умолчанию `%LOCALAPPDATA%\Programs\MediaConverter` (автотест ставил в `%TEMP%`). Автотест установщика проверяет только silent-режим.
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

### Сборка и проверка установщика

- `installer\build-installer.ps1` читает версию из `[workspace.package]` в `Cargo.toml`; проверяет наличие `app\MediaConverter.exe`, `app\MediaConverterShell.dll`, `app\engine.lock.json`, `app\engine\ffmpeg.exe`, `app\engine\ffprobe.exe`, корневого `engine.lock.json`, лицензий и `installer\README.txt`; сверяет SHA-256 `app\engine.lock.json` с корневым `engine.lock.json`, SHA-256 движка с lock-файлом и вывод `app\MediaConverter.exe --version` с версией; затем вызывает ISCC с `/DAppVersion=<version>` и пишет `dist\MediaConverterSetup-<version>.exe` и `dist\SHA256SUMS.txt`.
- Запуск: `powershell -NoProfile -ExecutionPolicy Bypass -File .\installer\build-installer.ps1` (ISCC ищется в `PATH` и стандартных каталогах Inno Setup 6; на этой машине — `%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe`, версия 6.7.3). Перед сборкой обновите `app\` из release-сборки и положите туда `engine\` из `vendor\ffmpeg\`.
- После изменения `installer\README.txt`, `installer\MediaConverter.iss`, `licenses\*` или `app\*` установщик нужно пересобрать, обновить ожидаемый SHA-256 в `README.md` и повторить `%TEMP%\mc-installer-verify.ps1`. Скрипт ожидает `dist\SHA256SUMS.txt` и сверяет установленные файлы с репозиторием. Автотест работает с реальными HKCU/HKLM и `%LOCALAPPDATA%\MediaConverter`: перед запуском сохраняет в `%TEMP%\mc-installer-verify\preserve` журналы, `engine-info.json` и исходную ARP-запись, а в `finally` восстанавливает их и вызывает `--repair`. Не запускайте его параллельно с другими проверками, использующими те же ключи/данные.
- Публикация релиза: `gh release create v<version> dist\MediaConverterSetup-<version>.exe dist\SHA256SUMS.txt --title "MediaConverter <version>" --notes "..."` (тег указывает на проверенный коммит `main`).

### Особенности окружения

- PowerShell 5.1 выводит кириллицу в консоль в DOS-кодировке. Для читаемого вывода: `[Console]::OutputEncoding=[Text.Encoding]::UTF8` и `-Encoding UTF8` у `Get-Content`; надёжнее перенаправлять вывод в UTF-8-файл.
- `$LASTEXITCODE` снимайте сразу после запуска exe/cmd, до других команд.
- `csc.exe` для C#-харнесса: `C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe`.
- Временные скрипты/харнессы/фикстуры проверок лежат в `%TEMP%` (`ClassicProbe.cs`, `ClassicProbe.exe`, `probe_one.jpg`, `mc-e2e-run.ps1`, `mc-e2e\`, `mc-e2e-work\`). Они не в репозитории и могут быть удалены при очистке `%TEMP%`; при необходимости воссоздайте их или перенесите в репозиторий осознанно.
- В C#-харнессе `CoInitializeEx` может вернуть `0x80010106` (`RPC_E_CHANGED_MODE`), если поток уже инициализирован; COM-вызовы при этом работают.
- `assets/fonts/` (PT Sans + `OFL.txt`) **отслеживается git**; файл шрифта встраивается в exe через `include_bytes!`, без него свежий клон не соберётся.
- `MediaConverter.exe` — GUI-subsystem приложение: в PowerShell `& .\MediaConverter.exe --version` печатает вывод, но `$LASTEXITCODE` может остаться пустым, потому что PowerShell не ждёт GUI-процесс. Для кодов возврата используйте `Start-Process -Wait -PassThru` или `ProcessStartInfo` с перенаправлением stdout/stderr (как в `installer/build-installer.ps1` и проверочных скриптах).
- `app/`, `vendor/ffmpeg/`, `target/`, `_cargo/`, `dist/` — локальные, в git не входят (`.gitignore`). `vendor/ffmpeg/` нужен для ручной сборки/установки движка и E2E; в чистом клоне его нет.
- `licenses\FFmpeg-GPL-3.0.txt` — копия `vendor\ffmpeg\LICENSE` (GPLv3), отслеживается git; `licenses\THIRD-PARTY.md` сгенерирован из `cargo tree --target x86_64-pc-windows-gnu --edges normal,build --format '{p}|{l}|{r}'` (148 сторонних крейтов) и при обновлении зависимостей требует перегенерации; `licenses\OFL.txt` — копия `assets\fonts\OFL.txt`.

## Архитектура

- `mc-core`: таблица форматов (`formats.rs`, 39 расширений = 11 изображений + 15 видео + 13 аудио), i18n (`ru`/`en`, ключи с плюрализацией), `probe` (ffprobe JSON; в `convert.rs` файлы пробятся параллельно непрерывными диапазонами, до `min(available_parallelism(), 8)` потоков, результаты в исходном порядке), `plan` (планирование пакета, аудиодорожки, разрешение, GIF), `args` (аргументы FFmpeg), `naming` (коллизии, ` (audio N)`), `subtitles` (извлечение текстовых субтитров в `<имя>-subtitles.txt`), `progress`, `engine` (lock-файл, SHA-256, проверка возможностей, `engine-info.json`, быстрый путь по валидному кэшу без подпроцессов), `queue` (параллельный batch для целей-изображений кроме GIF и аудио: пул до `min(available_parallelism(), 4)` потоков; видео и GIF последовательно; job objects, отмена всех активных заданий, очистка временных файлов, сводка в исходном порядке заданий), `paths` (расширенные пути, `FsOps`), `error` (классификация stderr и локализация причин).
- `mc-app`: точка входа, CLI (clap, `OsString`), сценарий конвертации/валидации, служебные команды `--install/--uninstall/--repair`, логгер `%LOCALAPPDATA%\MediaConverter\logs\app.log`.
- `mc-ui`: egui/eframe — окно прогресса, окно стадии «Подготовка…» для `--settings` (открывается сразу, `ffprobe` идёт в фоновом потоке, затем в том же окне диалог настроек) и диалог «С настройками…».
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
- Логи: `%LOCALAPPDATA%\MediaConverter\logs\app.log`, UTF-8 без BOM, `время (ISO 8601 локальное с offset) | УРОВЕНЬ | модуль | сообщение`, ротация при >2 МБ до `app.log.1..3` под мьютексом `Local\MediaConverter.Log`; занятость мьютекса не должна ронять запись. Для диагностики производительности на уровне info пишутся тайминги этапов: `engine check took <N> ms`, `probing took <N> ms for <M> files`, `batch took <N> ms`.
- Заголовки и подсказки меню берутся из `mc-core::i18n` по текущему языку Windows при каждом `QueryContextMenu`/`GetCommandString`; в реестре локализованные строки не хранятся. При смене языка Windows `--repair` или следующий запуск конвертации перерегистрирует ключи.

## Что проверяют имеющиеся проверки

- Unit/integration Rust-тесты (177): таблица форматов/семейства/алиасы, i18n и плюрализация, классификация ошибок FFmpeg, COM-обработчик (выбор путей, допустимые цели, `GetCommandString`, `InvokeCommand`/`--paths-file`, счётчики объектов), реестр (mock: 39 ключей `shellex`, legacy-очистка, HKLM-фолбэк при наличии/отсутствии прав), CLI-парсинг/валидация, логика очереди/движка/субтитров/именования; дополнительно — быстрый путь проверки движка без подпроцессов, параллельный `ffprobe` и подготовка окна `--settings`, параллельный пул заданий/отмена всех активных процессов/очистка временных файлов, таймаут `ffprobe` 30 с, отображение нескольких активных заданий в прогрессе, пресеты скорости кодировщиков по качеству (x264/VP9/PNG) и футер настроек для больших пакетов/GIF/аудиодорожек. Все тесты должны реально проверять поведение; пустые/no-op тесты и `assert!(true)` не допускаются.
- `%TEMP%\mc-installer-verify.ps1` (E2E установщика Inno Setup, 130 проверок): см. раздел «Сборка и проверка установщика» и «Текущее состояние». Установщик и проверка не входят в git; скрипт проверки лежит только в `%TEMP%`.
- `%TEMP%\ClassicProbe.exe` (нативный C# против установленной `MediaConverterShell.dll`): прямой COM (`CoCreateInstance`), shell-путь (`IShellFolder::GetUIObjectOf`), построение подменю, заголовки/разделитель, скрытие при смешанных семьях/неподдерживаемых типах/папках, `GetCommandString`, `InvokeCommand` с реальным PNG→JPG и настройками, освобождение ссылок.
- E2E `%TEMP%\mc-e2e-run.ps1`: использует установленный `%LOCALAPPDATA%\MediaConverter\MediaConverter.exe` и его движок; синтетические фикстуры в `%TEMP%\mc-e2e`, рабочая папка `%TEMP%\mc-e2e-work` пересоздаётся. Покрывает PNG→JPG с кириллическим именем без изменения исходника и без временных файлов; видео с двумя аудиодорожками → `two_audio (audio 1).mp3` + `(audio 2).mp3`; одну дорожку → `plain.mp3`; видео → MP4/MKV/WEBM/AVI с сохранением дорожек/языков; `mov_text` → MKV (exit 5, точный локализованный stderr, нет выхода/темпов); WebVTT WebM → MKV со встроенными субтитрами; MKV → MP4 с сайдкаром (BOM/CRLF/содержимое/главы/без встроенных субтитров); `mov_text` → MP4; коллизии имён; CLI-коды 2/3 и сообщения; `--version`/`--help`; `--paths-file` (BOM, пустые строки, удаление файла); запись в лог без BOM/NUL, stderr FFmpeg, код 5 и пути сайдкаров.
- Проверка кодов возврата и вывода CLI в PowerShell: помните, что `$LASTEXITCODE` нужно снимать сразу после запуска exe, а вывод с кириллицей — в UTF-8-файл.

## Чек-лист изменений

1. Прочитать релевантный раздел `SPECIFICATION.md`; не менять поведение вне scope.
2. Внести код и осмысленные регрессионные тесты; не добавлять заглушки/тавтологии.
3. Запустить `cargo test --workspace` (с ASCII `CARGO_TARGET_DIR`) и добиться 0 failed.
4. Если менялись не-тестовые исходники — пересобрать release, синхронизировать `app\` и `%LOCALAPPDATA%\MediaConverter\`, выполнить `--repair`, перезапустить/обновить Проводник при необходимости, повторить COM- и E2E-проверки. Если менялись упаковываемые установщиком файлы (`installer\README.txt`, `installer\MediaConverter.iss`, `licenses\*`, `app\*`) — пересобрать установщик, обновить SHA-256 в `README.md` и повторить `%TEMP%\mc-installer-verify.ps1`.
5. Обновить `README.md` при изменении пользовательского поведения и эту памятку при изменении процесса/архитектуры; при изменении требований — `SPECIFICATION.md`.
6. Проверить `git status` (не коммитить `app/`, `vendor/`, `target/`, временные логи и скрипты), сделать коммит и при необходимости `git push origin main`. Не заявлять о ручной проверке Проводника/Windows 10/установщика, если она реально не выполнялась.
