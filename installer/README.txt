MediaConverter 0.1.0 — per-user installer for Windows 10/11 x64.

What this installs
- MediaConverter.exe — the application (GUI + CLI).
- MediaConverterShell.dll — classic COM handler for the Explorer context menu (IContextMenu/IShellExtInit).
- engine\ffmpeg.exe and engine\ffprobe.exe — the bundled FFmpeg engine (gyan.dev "release essentials", GPLv3).
- engine.lock.json — version, SHA-256 and capability checks for the engine (read-only).
- licenses\ — license texts for MediaConverter (MIT, Apache-2.0), FFmpeg (GPLv3), the bundled font (OFL) and dependencies.
- README.txt — this file.

Installation
- No administrator rights are required. The installer writes only to %LOCALAPPDATA%\Programs\MediaConverter and registers the per-user context menu in HKCU.
- On systems with UAC disabled (EnableLUA=0), run MediaConverter.exe --install (or --repair) once as administrator to additionally mirror the COM CLSID to HKLM (best-effort; without rights this step is skipped).
- The installer does not install services, drivers, scheduled tasks, autostart entries, or open network ports. It does not download anything.

After installation
- Windows 10: right-click a supported media file → "Конвертировать".
- Windows 11: right-click → "Показать дополнительные параметры" (Show more options) → "Конвертировать". The new Windows 11 menu is not supported by design.
- If the menu does not appear immediately: press F5 or restart Explorer.

Usage
- A format item (JPG, MP4, MP3, …) starts a quick conversion with "Medium" quality and a progress window.
- "С настройками…" opens the settings dialog (format, quality, resolution, GIF options, audio track).
- CLI examples:
  MediaConverter.exe --fast --to jpg "photo.png"
  MediaConverter.exe --settings "clip.mp4"
  MediaConverter.exe --no-ui --fast --to mp3 "clip.mp4"

Uninstallation
- Use "Apps & features" → MediaConverter → Uninstall, or run the uninstaller from %LOCALAPPDATA%\Programs\MediaConverter\unins000.exe.
- Uninstall removes the per-user menu keys, the COM CLSID in HKCU (and the HKLM mirror if it was created with admin rights), engine-info.json, and the application files. Logs are removed by the uninstaller.

Notes
- The installer and the application are not code-signed. SmartScreen may warn about an unrecognized app; this is expected.
- FFmpeg is a separate GPLv3 program included in the distribution. Source: https://www.gyan.dev/ffmpeg/builds/ and https://github.com/FFmpeg/FFmpeg.
- No network access is performed at install time or at runtime.
