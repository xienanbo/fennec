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
DefaultDirName={code:GetDefaultDir}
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
; 不设置 AppMutex：它会让卸载器在启动时要求用户手动关闭程序。
; 安装时由 CloseApplications 关闭占用文件的程序；卸载时由 [UninstallRun] 自动结束。
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription=Fennec Setup

[Languages]
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: checkedonce
Name: "autostart"; Description: "登录时启动 Fennec"; GroupDescription: "附加任务："; Flags: unchecked

[Files]
Source: "..\target\x86_64-pc-windows-gnu\release\fennec.exe"; DestDir: "{app}"; DestName: "Fennec.exe"; Flags: ignoreversion
Source: "Fennec.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Fennec"; Filename: "{app}\Fennec.exe"; IconFilename: "{app}\Fennec.ico"
Name: "{autodesktop}\Fennec"; Filename: "{app}\Fennec.exe"; IconFilename: "{app}\Fennec.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Fennec"; ValueData: """{app}\Fennec.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
; 安装完成后刷新 Explorer 图标缓存，避免桌面/开始菜单继续显示旧图标
Filename: "{sys}\ie4uinit.exe"; Parameters: "-show"; Flags: runhidden waituntilterminated
Filename: "{app}\Fennec.exe"; Description: "启动 Fennec"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; 卸载时先结束正在运行的 Fennec，再清理自启项；两步都在删除文件之前执行
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM {#MyAppExeName}"; Flags: runhidden waituntilterminated; RunOnceId: "KillFennec"
Filename: "{sys}\reg.exe"; Parameters: "delete ""HKCU\Software\Microsoft\Windows\CurrentVersion\Run"" /v Fennec /f"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveAutostart"

[Code]
function GetDefaultDir(Param: String): String;
begin
  if DirExists('D:\') then
    Result := 'D:\Program Files\Fennec'
  else
    Result := ExpandConstant('{autopf}\Fennec');
end;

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
