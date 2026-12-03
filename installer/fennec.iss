#define MyAppName "Fennec"
; 发布脚本用 ISCC /DMyAppVersion=x.y.z 覆盖；直接编译时用下面的默认值
#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif
#define MyAppPublisher "xienanbo"
#define MyAppURL "https://github.com/xienanbo/fennec"
#define MyAppExeName "Fennec.exe"

[Setup]
AppId={{C4D2E8B1-6F3A-4B72-8C1D-2E3F4A5B6C7D}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={autopf}\Fennec
DefaultGroupName=Fennec
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=Fennec-Setup-{#MyAppVersion}
SetupIconFile=Fennec.ico
UninstallDisplayIcon={app}\Fennec.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; 静默升级时由 Fennec 先退出，助手等待互斥量释放后再启动安装器
AppMutex=Fennec.SingleInstance
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription=Fennec Setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional tasks:"; Flags: checkedonce
Name: "autostart"; Description: "Start Fennec when I sign in"; GroupDescription: "Additional tasks:"; Flags: unchecked

[Files]
Source: "..\target\x86_64-pc-windows-gnu\release\fennec.exe"; DestDir: "{app}"; DestName: "Fennec.exe"; Flags: ignoreversion
Source: "Fennec.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Fennec"; Filename: "{app}\Fennec.exe"; IconFilename: "{app}\Fennec.ico"
Name: "{autodesktop}\Fennec"; Filename: "{app}\Fennec.exe"; IconFilename: "{app}\Fennec.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Fennec"; ValueData: """{app}\Fennec.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\Fennec.exe"; Description: "Launch Fennec"; Flags: nowait postinstall skipifsilent

[Code]
procedure MigrateOldConfig();
var
  OldFile, NewDir, NewFile: String;
begin
  OldFile := ExpandConstant('{userappdata}\NetSpeedTray\config.ini');
  NewDir := ExpandConstant('{userappdata}\Fennec');
  NewFile := NewDir + '\config.ini';
  if FileExists(OldFile) and not FileExists(NewFile) then
  begin
    ForceDirectories(NewDir);
    CopyFile(OldFile, NewFile, False);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    MigrateOldConfig();
end;
