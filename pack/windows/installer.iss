; installer.iss — Inno Setup 模板 (由 scripts/pack.py 渲染, 无需手动编辑)
; 占位符 {{xxx}} 在打包时被 release.toml 中的值替换
; 公司字段 AppPublisher 为校验字段, 修改需同步公司校验流程

#ifndef AppVersion
  #define AppVersion "{{version}}"
#endif
#ifndef CurrentDate
  #define CurrentDate "{{date}}"
#endif
#define MyAppName "{{app_name}}"
;App软件发布地址，统一写官网，没有太大影响
#define MyAppURL "{{homepage}}"
#define MyAppExeName "{{main_exe}}"
;发布者/公司字段 — 公司校验字段 (修改需同步校验流程)
#define AppPublisher "{{company}}"

[Setup]
; Unique app ID (每个项目固定, 来自 release.toml [windows].app_id)
AppId={{app_id}}
AppName={#MyAppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={{default_dir}}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
; scripts/pack.py 会将产物写入项目配置的输出目录。
OutputDir=..
OutputBaseFilename={{package_name}}
Compression=lzma
SolidCompression=yes
WizardStyle=modern
{{setup_icon_entry}}
UninstallDisplayIcon={app}\{#MyAppExeName}
; 防止重复安装
AppMutex={#MyAppName}_Mutex

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add to PATH environment variable"; GroupDescription: "System integration:"

[Files]
{{files_entries}}

[Icons]
{{icons_entries}}

[Code]
const
  EnvironmentKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';

var
  UninstallKey: String;

// 初始化变量
procedure InitializeWizard;
begin
  UninstallKey := 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{#SetupSetting("AppId")}_is1';
end;

// 检测应用是否已安装
function IsAppInstalled: Boolean;
var
  InstalledVersion: String;
  Names: TArrayOfString;
  I: Integer;
  UninstPath: String;
begin
  Result := False;

  // 方法1: 通过精确的卸载键检查
  if RegQueryStringValue(HKEY_LOCAL_MACHINE, UninstallKey, 'DisplayName', InstalledVersion) then
  begin
    Result := True;
    Exit;
  end;

  // 方法2: 通过应用名称搜索所有卸载键
  if RegGetSubkeyNames(HKEY_LOCAL_MACHINE, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', Names) then
  begin
    for I := 0 to GetArrayLength(Names) - 1 do
    begin
      UninstPath := 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\' + Names[I];
      if RegQueryStringValue(HKEY_LOCAL_MACHINE, UninstPath, 'DisplayName', InstalledVersion) then
      begin
        if Pos(ExpandConstant('{#MyAppName}'), InstalledVersion) > 0 then
        begin
          UninstallKey := UninstPath;
          Result := True;
          Exit;
        end;
      end;
    end;
  end;

  // 方法3: 同样检查64位注册表（如果适用）
  if IsWin64 then
  begin
    if RegGetSubkeyNames(HKEY_LOCAL_MACHINE_64, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', Names) then
    begin
      for I := 0 to GetArrayLength(Names) - 1 do
      begin
        UninstPath := 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\' + Names[I];
        if RegQueryStringValue(HKEY_LOCAL_MACHINE_64, UninstPath, 'DisplayName', InstalledVersion) then
        begin
          if Pos(ExpandConstant('{#MyAppName}'), InstalledVersion) > 0 then
          begin
            UninstallKey := UninstPath;
            Result := True;
            Exit;
          end;
        end;
      end;
    end;
  end;
end;

// 获取已安装的版本号
function GetInstalledVersion: String;
var
  InstalledVersion: String;
begin
  // 首先尝试获取 DisplayVersion
  if RegQueryStringValue(HKEY_LOCAL_MACHINE, UninstallKey, 'DisplayVersion', InstalledVersion) then
    Result := InstalledVersion
  else
  // 如果没有 DisplayVersion，则尝试从 DisplayName 提取
  if RegQueryStringValue(HKEY_LOCAL_MACHINE, UninstallKey, 'DisplayName', InstalledVersion) then
    Result := InstalledVersion
  else
    Result := 'unknown version';
end;

// 初始化检查
function InitializeSetup: Boolean;
var
  InstalledVersion: String;
  UninstString: String;
  ResultCode: Integer;
  AppName: String;
begin
  Result := True;
  AppName := ExpandConstant('{#MyAppName}');

  // 检查是否已安装
  if IsAppInstalled then
  begin
    InstalledVersion := GetInstalledVersion;

    // Use English messages
    if MsgBox(AppName + ' ' + InstalledVersion + ' is already installed.' + #13#10 +
              'Do you want to uninstall the existing version and continue?', mbConfirmation, MB_YESNO) = IDYES then
    begin
      // Uninstall existing version
      if RegQueryStringValue(HKEY_LOCAL_MACHINE, UninstallKey, 'UninstallString', UninstString) then
      begin
        UninstString := RemoveQuotes(UninstString);
        if Exec(UninstString, '/SILENT', '', SW_SHOW, ewWaitUntilTerminated, ResultCode) then
        begin
          // Wait for uninstall to complete
          Sleep(1000);
        end
        else
        begin
          MsgBox('Unable to uninstall the existing version. Please uninstall manually and try again.', mbError, MB_OK);
          Result := False;
        end;
      end
      else
      begin
        MsgBox('Could not find uninstall information. Please uninstall manually and try again.', mbError, MB_OK);
        Result := False;
      end;
    end
    else
    begin
      Result := False;
    end;
  end;
end;

procedure EnvAddPath(Path: string);
var
  Paths: string;
begin
  { Get the current PATH value }
  if not RegQueryStringValue(HKEY_LOCAL_MACHINE, EnvironmentKey, 'Path', Paths) then
    Paths := '';

  { Only add if not already in the path }
  if Pos(';' + Uppercase(Path) + ';', ';' + Uppercase(Paths) + ';') = 0 then begin
    Paths := Paths + ';' + Path + ';';
    RegWriteStringValue(HKEY_LOCAL_MACHINE, EnvironmentKey, 'Path', Paths);
  end;
end;

procedure EnvRemovePath(Path: string);
var
  Paths: string;
  P: Integer;
begin
  { Get the current PATH value }
  if not RegQueryStringValue(HKEY_LOCAL_MACHINE, EnvironmentKey, 'Path', Paths) then
    Paths := '';

  { Remove path if found }
  P := Pos(';' + Uppercase(Path) + ';', ';' + Uppercase(Paths) + ';');
  if P = 0 then exit;

  Delete(Paths, P, Length(Path) + 1);
  RegWriteStringValue(HKEY_LOCAL_MACHINE, EnvironmentKey, 'Path', Paths);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then begin
    if WizardIsTaskSelected('addtopath') then
      EnvAddPath(ExpandConstant('{app}'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then begin
    EnvRemovePath(ExpandConstant('{app}'));
  end;
end;
