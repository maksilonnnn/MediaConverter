#define AppName "MediaConverter"
#define AppVersion "0.1.0"
#define AppId "{{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}}"
#define AppPublisher "maksilonnnn"
#define AppExeName "MediaConverter.exe"
#define AppDllName "MediaConverterShell.dll"
#define AppEngineLock "engine.lock.json"
#define AppEngineDir "engine"
#define SourceRoot "C:\Users\Leshik\Desktop\жееесть"
#define AppReadme "README.txt"

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\MediaConverter
DefaultGroupName=MediaConverter
AllowNoIcons=yes
OutputDir=.
OutputBaseFilename=MediaConverterSetup-0.1.0
SetupIconFile=
Compression=lzma2/ultra
InternalCompressLevel=ultra
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.10240
PrivilegesRequired=lowest
AppMutex=Local\MediaConverter.App
WizardImageFile=compiler:WizModernImage.bmp
WizardSmallImageFile=compiler:WizModernSmallImage.bmp
LanguageDetectionMethod=uiLanguage

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\app\MediaConverter.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\MediaConverterShell.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\engine.lock.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\engine\ffmpeg.exe"; DestDir: "{app}\engine"; Flags: ignoreversion
Source: "..\app\engine\ffprobe.exe"; DestDir: "{app}\engine"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\assets\fonts\OFL.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "README.txt"; DestDir: "{app}"; DestName: "README.txt"; Flags: ignoreversion

[UninstallRun]
Filename: "{app}\MediaConverter.exe"; Parameters: "--uninstall"; Flags: runhidden waituntilidle

[Code]
procedure CurStepChanged(CurStep: TSetupStep);
var
  ExePath: string;
  ResultCode: Integer;
begin
  if CurStep = ssPostInstall then
  begin
    ExePath := ExpandConstant('{app}\MediaConverter.exe');
    if not Exec(ExePath, '--install --app-dir "' + ExpandConstant('{app}') + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    begin
      MsgBox('Installation step failed: unable to run MediaConverter.exe --install', mbError, MB_OK);
      Abort;
    end;
    if ResultCode <> 0 then
    begin
      MsgBox(Format('Installation step failed: MediaConverter.exe --install returned exit code %d. See %%LOCALAPPDATA%%\MediaConverter\logs\app.log.', [ResultCode]), mbError, MB_OK);
      Abort;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ExePath: string;
  ResCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    ExePath := ExpandConstant('{app}\MediaConverter.exe');
    if FileExists(ExePath) then
      Exec(ExePath, '--uninstall', '', SW_HIDE, ewWaitUntilTerminated, ResCode);
  end;
end;
