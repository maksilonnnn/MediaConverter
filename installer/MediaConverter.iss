; MediaConverter per-user installer (Inno Setup 6.3+).
; Build with installer\build-installer.ps1; it reads the version from Cargo.toml
; and passes it as /DAppVersion=<version>.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#define AppName "MediaConverter"
#define AppId "{{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}}"
#define AppPublisher "maksilonnnn"
#define AppExeName "MediaConverter.exe"
#define AppDllName "MediaConverterShell.dll"
#define AppEngineLock "engine.lock.json"
#define AppEngineDir "engine"
#define AppReadme "README.txt"
#define AppClsid "{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}"
#define ProjectUrl "https://github.com/maksilonnnn/MediaConverter"
#define ReleasesUrl ProjectUrl + "/releases"

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#ProjectUrl}
AppSupportURL={#ReleasesUrl}
AppUpdatesURL={#ReleasesUrl}
VersionInfoVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\MediaConverter
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
AllowNoIcons=yes
OutputDir=..\dist
OutputBaseFilename=MediaConverterSetup-{#AppVersion}
Compression=lzma2/ultra
InternalCompressLevel=ultra
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.10240
PrivilegesRequired=lowest
AppMutex=Local\MediaConverter.App
UninstallDisplayName={#AppName} {#AppVersion}
UninstallDisplayIcon={app}\{#AppExeName}
LanguageDetectionMethod=uiLanguage
ChangesAssociations=yes

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
ru.InstallExecFailed=Не удалось запустить MediaConverter.exe для регистрации программы. Установите MediaConverter повторно или обратитесь к разделу «Устранение неполадок» в README.
en.InstallExecFailed=Could not run MediaConverter.exe to register the application. Please reinstall MediaConverter or see "Troubleshooting" in README.
ru.InstallStepFailed=Не удалось завершить установку: MediaConverter.exe --install вернул код %1. Установка отменена. Подробности записаны в журнал: %2. Исправьте проблему и запустите установщик снова.
en.InstallStepFailed=Setup could not finish: MediaConverter.exe --install returned code %1. Installation was aborted. Details were written to the log: %2. Fix the problem and run Setup again.

[Files]
Source: "..\app\MediaConverter.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\MediaConverterShell.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\engine.lock.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\engine\ffmpeg.exe"; DestDir: "{app}\engine"; Flags: ignoreversion
Source: "..\app\engine\ffprobe.exe"; DestDir: "{app}\engine"; Flags: ignoreversion
Source: "{#AppReadme}"; DestDir: "{app}"; DestName: "{#AppReadme}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}\licenses"; DestName: "LICENSE-MIT"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}\licenses"; DestName: "LICENSE-APACHE"; Flags: ignoreversion
Source: "..\licenses\OFL.txt"; DestDir: "{app}\licenses"; DestName: "OFL.txt"; Flags: ignoreversion
Source: "..\licenses\FFmpeg-GPL-3.0.txt"; DestDir: "{app}\licenses"; DestName: "FFmpeg-GPL-3.0.txt"; Flags: ignoreversion
Source: "..\licenses\THIRD-PARTY.md"; DestDir: "{app}\licenses"; DestName: "THIRD-PARTY.md"; Flags: ignoreversion

[UninstallRun]
Filename: "{app}\{#AppExeName}"; Parameters: "--uninstall"; WorkingDir: "{app}"; Flags: runhidden waituntilterminated skipifdoesntexist; RunOnceId: "MediaConverterUninstall"

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\MediaConverter\logs"
Type: files; Name: "{localappdata}\MediaConverter\engine-info.json"
Type: dirifempty; Name: "{localappdata}\MediaConverter"

[Code]
const
  OwnClsidKey = 'Software\Classes\CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}';
  FileAssociationsKey = 'Software\Classes\SystemFileAssociations';

procedure CleanupOwnRegistryKeys;
var
  Names: TArrayOfString;
  I: Integer;
  Base: String;
begin
  // Safe fallback for uninstall when MediaConverter.exe is missing or --uninstall failed.
  // Only our own named keys are deleted; associations and other handlers are untouched.
  if RegGetSubkeyNames(HKCU, FileAssociationsKey, Names) then
  begin
    for I := 0 to GetArrayLength(Names) - 1 do
    begin
      Base := FileAssociationsKey + '\' + Names[I];
      RegDeleteKeyIncludingSubkeys(HKCU, Base + '\shellex\ContextMenuHandlers\MediaConverter');
      RegDeleteKeyIncludingSubkeys(HKCU, Base + '\shell\MediaConverter');
    end;
  end;
  RegDeleteKeyIncludingSubkeys(HKCU, OwnClsidKey);
  // Best effort: remove the machine-wide fallback only when the uninstaller has rights.
  RegDeleteKeyIncludingSubkeys(HKLM, OwnClsidKey);
  // ChangesAssociations=yes makes Inno Setup call SHChangeNotify after uninstall.
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ExePath, LogPath: String;
  ResultCode: Integer;
begin
  if CurStep = ssPostInstall then
  begin
    ExePath := ExpandConstant('{app}\{#AppExeName}');
    if not Exec(ExePath, '--install --app-dir "' + ExpandConstant('{app}') + '"', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    begin
      MsgBox(CustomMessage('InstallExecFailed'), mbError, MB_OK);
      Abort;
    end;
    if ResultCode <> 0 then
    begin
      LogPath := ExpandConstant('{localappdata}\MediaConverter\logs\app.log');
      MsgBox(FmtMessage(CustomMessage('InstallStepFailed'), [ResultCode, LogPath]), mbError, MB_OK);
      Abort;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    CleanupOwnRegistryKeys;
end;
