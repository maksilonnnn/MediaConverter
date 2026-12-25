MediaConverter 0.1.0
Конвертер изображений, видео и аудио для Windows 10/11 x64
https://github.com/maksilonnnn/MediaConverter

Установка завершена. Права администратора и доступ в интернет не нужны:
всё необходимое уже установлено в выбранную вами папку (по умолчанию
%LOCALAPPDATA%\Programs\MediaConverter).

КАК ПОЛЬЗОВАТЬСЯ
1. Откройте папку с файлом, который нужно конвертировать.
2. Нажмите на файл правой кнопкой мыши:
   - Windows 11: «Показать дополнительные параметры» (Show more options)
     -> «Конвертировать»;
   - Windows 10: сразу «Конвертировать».
   В новом (современном) меню Windows 11 пункта MediaConverter нет — это
   ограничение Windows, используйте «Показать дополнительные параметры»
   или клавиши Shift+F10.
3. Выберите формат (например, JPG, PNG, MP4, MP3) для быстрой конвертации
   или «С настройками…», чтобы указать формат, качество, разрешение,
   параметры GIF и звуковую дорожку.
4. Результат появится рядом с исходным файлом. Исходный файл не изменяется,
   существующие файлы не перезаписываются — при совпадении имени добавляется
   « (1)», « (2)» и т. д.

Поддерживаются 39 расширений: изображения JPG/JPEG/JFIF, PNG, WEBP, BMP,
GIF, TIF/TIFF, TGA, ICO; видео MP4/M4V, MOV, MKV, WEBM, AVI, WMV, FLV,
MPG/MPEG, TS/MTS/M2TS, 3GP, OGV; аудио MP3, WAV, FLAC, M4A/AAC, OGG/OGA,
OPUS, WMA, AIF/AIFF, MKA, AC3. Встроенный FFmpeg 9.1 (GPLv3) уже входит в
комплект; отдельно скачивать или устанавливать FFmpeg не нужно.

ЕСЛИ МЕНЮ НЕ ПОЯВИЛОСЬ
- Убедитесь, что Проводник обновлён: нажмите F5 или перезапустите Проводник.
- Запустите из каталога установки:
      MediaConverter.exe --repair
  (команда перерегистрирует меню в HKCU и проверит движок).
- На нестандартной системе с полностью отключённым UAC (EnableLUA=0)
  Проводник не видит per-user COM-регистрацию. Однократно запустите
  MediaConverter.exe --repair от имени администратора — тогда тот же CLSID
  будет дополнительно зарегистрирован в HKLM.
- Журнал: %LOCALAPPDATA%\MediaConverter\logs\app.log

УДАЛЕНИЕ
Параметры Windows -> Приложения -> Установленные приложения ->
MediaConverter -> Удалить. Можно также запустить
%LOCALAPPDATA%\Programs\MediaConverter\unins000.exe.
Удаляются файлы программы, ключи меню/COM в реестре, журналы и
engine-info.json. Внешний FFmpeg, установленный другими программами, не
затрагивается.

SMARTSCREEN И АНТИВИРУС
Установщик и программа не подписаны сертификатом (код-сигнинг не
используется). Windows SmartScreen может показать предупреждение
«Windows защитила ваш компьютер»: нажмите «Подробнее» -> «Выполнить в любом
случае». Это ожидаемо для неподписанного open-source установщика.

КОМАНДНАЯ СТРОКА (для опытных пользователей)
  MediaConverter.exe --fast --to jpg "photo.png"
  MediaConverter.exe --settings "video.mp4"
  MediaConverter.exe --no-ui --fast --to mp3 "video.mp4"
  MediaConverter.exe --version
  MediaConverter.exe --repair
  MediaConverter.exe --uninstall

ЛИЦЕНЗИИ
- Код MediaConverter: MIT OR Apache-2.0 (licenses\LICENSE-MIT,
  licenses\LICENSE-APACHE).
- FFmpeg 9.1: GPL-3.0-or-later (licenses\FFmpeg-GPL-3.0.txt).
- Шрифт PT Sans: SIL OFL 1.1 (licenses\OFL.txt).
- Сторонние Rust-крейты: licenses\THIRD-PARTY.md.
FFmpeg — отдельная программа, исходный код: https://ffmpeg.org/ и
https://github.com/FFmpeg/FFmpeg/commit/74e4393595.

======================================================================

MediaConverter 0.1.0 — image, video and audio converter for Windows 10/11 x64

Installation is complete. No administrator rights or Internet connection are
required. Everything is installed in the folder you selected (default:
%LOCALAPPDATA%\Programs\MediaConverter).

HOW TO USE
1. Right-click a supported file in File Explorer:
   - Windows 11: "Show more options" -> "Convert" (the new compact Windows 11
     menu is not supported by design);
   - Windows 10: "Convert" directly.
2. Pick a target format for a quick conversion, or "With settings…" to choose
   format, quality, resolution, GIF width/frame rate and the audio track.
3. Output files are created next to the source; source files are never changed
   and existing files are never overwritten.

TROUBLESHOOTING
- Press F5 or restart Explorer if the menu does not appear immediately.
- Run "MediaConverter.exe --repair" from the installation directory.
- Log: %LOCALAPPDATA%\MediaConverter\logs\app.log

UNINSTALL
Settings -> Apps -> Installed apps -> MediaConverter -> Uninstall, or run
%LOCALAPPDATA%\Programs\MediaConverter\unins000.exe. Program files, menu/COM
registry keys, logs and engine-info.json are removed.

The installer and application are not code-signed, so SmartScreen may warn.
Choose "More info" -> "Run anyway". FFmpeg 9.1 is bundled under GPLv3; see
licenses\ for all license texts and notices.
