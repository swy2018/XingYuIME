; 星语输入法 (XingYu IME) — Commercial-Grade Windows x64 + x86 WoW64 Inno Setup 6 Installer
; Hardened transactional installer:
; - WIN01/05/06/08: Uses fixed signed-ready `-File xingyu_setup_helper.ps1 -AppDir <path>` (zero inline quote injection,
;   path-verified process termination, checked scheduled-task creation/removal on autostart toggle).
; - WIN02: Explicitly checks `ResultCode = 0` for x64 + x86 `regsvr32` during both install & uninstall.
; - WIN03/04/07: Retains exact product backup filenames, aborts cleanly if a DLL cannot be moved aside,
;   rolls back automatically if install fails, and never uses broad `*.old.*` wildcards on uninstall.

#ifndef MyAppVersion
  #define MyAppVersion "1.0.2"
#endif

#ifndef MyAppNumericVersion
  #define MyAppNumericVersion "1.0.2"
#endif

#ifndef StagingDir
  #define StagingDir "..\..\..\dist-win"
#endif

#ifndef OutputDir
  #define OutputDir "..\..\..\dist-installer"
#endif

#define MyAppName "星语输入法 (XingYu IME)"
#define MyAppShortName "星语输入法"
#define MyAppPublisher "XingYu IME Contributors"
#define MyAppURL "https://swy2018.github.io/XingYuIME/"
#define MyAppRepoURL "https://github.com/swy2018/XingYuIME"
#define MyAppStudioExe "xingyu-studio.exe"
#define MyAppServerExe "XingYuServer.exe"

[Setup]
AppId={{B7E49A21-6C5F-4E93-8A12-9F3C4E8A7101}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppShortName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppRepoURL}/issues
AppUpdatesURL={#MyAppRepoURL}/releases
DefaultDirName={autopf}\XingYuIME
DefaultGroupName={#MyAppShortName}
DisableProgramGroupPage=yes
AllowNoIcons=yes
LicenseFile=..\..\..\LICENSE
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=..\..\..\assets\icons\xingyu.ico
WizardImageFile=wizard-sidebar.bmp
WizardSmallImageFile=wizard-small.bmp
WizardImageStretch=no
UninstallDisplayIcon={app}\xingyu.ico
UninstallDisplayName={#MyAppName}
OutputDir={#OutputDir}
OutputBaseFilename=XingYuIME-{#MyAppVersion}-Setup-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
ChangesEnvironment=no
VersionInfoVersion={#MyAppNumericVersion}.0
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription=星语输入法 (XingYu IME) Windows x64/x86 商业级三语输入法安装程序
VersionInfoProductName=XingYu IME
VersionInfoCopyright=Copyright (c) 2026 XingYu IME Contributors (Apache-2.0)

[Languages]
Name: "ChineseSimplified"; MessagesFile: "compiler:Default.isl,ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
english.TaskDesktop=Create a desktop shortcut for XingYu Studio (Settings)
english.TaskAutoStart=Start XingYu candidate service with elevated privileges at logon (for admin windows & fullscreen games)
english.TaskStartMenu=Create Start Menu shortcuts
english.LaunchStudio=Launch XingYu Studio (Settings) after installation
english.StatusRegisterTSF=Registering 64-bit & 32-bit Windows TSF IME components...
english.StatusSetupTask=Configuring elevated logon task for XingYu Server...
english.StatusStartServer=Starting XingYu IME candidate server...
english.StatusUnregisterTSF=Unregistering Windows TSF IME components...

japanese.TaskDesktop=デスクトップに「星語設定センター (XingYu Studio)」のショートカットを作成する
japanese.TaskAutoStart=ログオン時に管理者権限で星語候補サービスを自動起動する（管理者ウィンドウ・フルスクリーンゲーム対応）
japanese.TaskStartMenu=スタートメニューにショートカットを作成する
japanese.LaunchStudio=インストール完了後に「星語設定センター (XingYu Studio)」を起動する
japanese.StatusRegisterTSF=64ビット / 32ビット Windows TSF IME コンポーネントを登録しています...
japanese.StatusSetupTask=星語サービスのログオン自動起動タスクを構成しています...
japanese.StatusStartServer=星語候補描画サービスを起動しています...
japanese.StatusUnregisterTSF=Windows TSF IME コンポーネントの登録を解除しています...

[Tasks]
Name: "autostart"; Description: "{cm:TaskAutoStart}"; GroupDescription: "系统集成 / System Integration:"
Name: "desktopicon"; Description: "{cm:TaskDesktop}"; GroupDescription: "快捷方式 / Shortcuts:"
Name: "startmenu"; Description: "{cm:TaskStartMenu}"; GroupDescription: "快捷方式 / Shortcuts:"

[Files]
; Core 64-bit Rust FFI + Direct2D Candidate Server + Studio + TSF COM DLL
Source: "{#StagingDir}\xingyu_ffi.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\XingYuServer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\XingYuTSF.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\xingyu-studio.exe"; DestDir: "{app}"; Flags: ignoreversion
; 32-bit WoW64 TSF COM DLL for 32-bit games & legacy apps (LoL, WeChat, Steam, etc.)
Source: "{#StagingDir}\x86\XingYuTSF.dll"; DestDir: "{app}\x86"; Flags: ignoreversion
; Fixed PowerShell setup/uninstall helper (passed via -File to eliminate quoting/injection issues)
Source: "xingyu_setup_helper.ps1"; DestDir: "{app}"; Flags: ignoreversion
; Icon & Legal Notices (Apache-2.0 / Privacy / Third-Party Notices)
Source: "{#StagingDir}\xingyu.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\PRIVACY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
; Optional private Twemoji color flag font (if staged)
Source: "{#StagingDir}\assets\fonts\Twemoji.Mozilla.ttf"; DestDir: "{app}\assets\fonts"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\星语设置中心 (XingYu Studio)"; Filename: "{app}\{#MyAppStudioExe}"; IconFilename: "{app}\xingyu.ico"; Tasks: startmenu
Name: "{group}\隐私政策 (PRIVACY)"; Filename: "{app}\PRIVACY.md"; Tasks: startmenu
Name: "{group}\卸载星语输入法"; Filename: "{uninstallexe}"; Tasks: startmenu
Name: "{autodesktop}\星语设置中心"; Filename: "{app}\{#MyAppStudioExe}"; IconFilename: "{app}\xingyu.ico"; Tasks: desktopicon

[Run]
; Optional launch of XingYu Studio on finish page (non-elevated as original user; blocked if install rolled back)
Filename: "{app}\{#MyAppStudioExe}"; WorkingDir: "{app}"; Description: "{cm:LaunchStudio}"; Flags: nowait postinstall skipifsilent runasoriginaluser; Check: CanLaunchPostInstall

[UninstallDelete]
; WIN07: Clean up ONLY exact product backup filenames left from live hot-swap upgrades; NEVER touch %APPDATA%\XingYuIME!
Type: files; Name: "{app}\XingYuTSF.dll.xingyu_bak.*"
Type: files; Name: "{app}\x86\XingYuTSF.dll.xingyu_bak.*"
Type: files; Name: "{app}\xingyu_ffi.dll.xingyu_bak.*"
Type: files; Name: "{app}\XingYuServer.exe.xingyu_bak.*"

[Code]
const
  MOVEFILE_DELAY_UNTIL_REBOOT = 4;

function MoveFileExW(lpExistingFileName, lpNewFileName: String; dwFlags: DWORD): BOOL;
  external 'MoveFileExW@kernel32.dll stdcall';

var
  TrackedTargets: array[0..3] of String;
  TrackedBackups: array[0..3] of String;
  TrackedCount: Integer;
  InstallCommitted: Boolean;
  InstallFailureCode: Integer;

function GetCustomSetupExitCode: Integer;
begin
  Result := InstallFailureCode;
end;

function CanLaunchPostInstall: Boolean;
begin
  Result := (InstallFailureCode = 0) and InstallCommitted;
end;

function RunHelperScript(const ScriptPath, ActionName, AppDir: String): Integer;
var
  PsExe, Params: String;
  ResultCode: Integer;
begin
  PsExe := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
  Params := '-NoProfile -ExecutionPolicy Bypass -File "' + ScriptPath + '" -Action ' + ActionName;
  if AppDir <> '' then
    Params := Params + ' -AppDir "' + AppDir + '"';
  if not Exec(PsExe, Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Result := -1
  else
    Result := ResultCode;
end;

function RunRegSvr32(const SysDir, DllPath: String; const Unregister: Boolean): Integer;
var
  ExePath, Params: String;
  ResultCode: Integer;
begin
  ExePath := AddBackslash(SysDir) + 'regsvr32.exe';
  if Unregister then
    Params := '/u /s "' + DllPath + '"'
  else
    Params := '/s "' + DllPath + '"';
  if not Exec(ExePath, Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Result := -1
  else
    Result := ResultCode;
end;

function RollbackTrackedBackups(const Dll64, Dll32: String; var Restored64, Restored32: Boolean): Boolean;
var
  I, Remaining: Integer;
  Ok, DelOk: Boolean;
  RemTargets: array[0..3] of String;
  RemBackups: array[0..3] of String;
begin
  Result := True;
  Restored64 := False;
  Restored32 := False;
  Remaining := 0;
  for I := TrackedCount - 1 downto 0 do
  begin
    Ok := False;
    if (TrackedBackups[I] <> '') and FileExists(TrackedBackups[I]) then
    begin
      DelOk := True;
      if FileExists(TrackedTargets[I]) then
        DelOk := DeleteFile(TrackedTargets[I]);
      Ok := DelOk and RenameFile(TrackedBackups[I], TrackedTargets[I]);
    end;
    if Ok then
    begin
      if (Dll64 <> '') and (CompareText(TrackedTargets[I], Dll64) = 0) then
        Restored64 := True
      else if (Dll32 <> '') and (CompareText(TrackedTargets[I], Dll32) = 0) then
        Restored32 := True;
    end
    else
    begin
      Result := False;
      RemTargets[Remaining] := TrackedTargets[I];
      RemBackups[Remaining] := TrackedBackups[I];
      Remaining := Remaining + 1;
    end;
  end;
  for I := 0 to Remaining - 1 do
  begin
    TrackedTargets[I] := RemTargets[I];
    TrackedBackups[I] := RemBackups[I];
  end;
  TrackedCount := Remaining;
end;

procedure CleanupTrackedBackups();
var
  I: Integer;
begin
  for I := 0 to TrackedCount - 1 do
  begin
    if (TrackedBackups[I] <> '') and FileExists(TrackedBackups[I]) then
    begin
      if not DeleteFile(TrackedBackups[I]) then
        MoveFileExW(TrackedBackups[I], '', MOVEFILE_DELAY_UNTIL_REBOOT);
    end;
  end;
  TrackedCount := 0;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  AppDir, HelperTmp, Stamp, TargetPath, BackupPath: String;
  Candidates: array[0..3] of String;
  I: Integer;
  Dummy64, Dummy32: Boolean;
begin
  Result := '';
  InstallCommitted := False;
  AppDir := ExpandConstant('{app}');

  // WIN03: If a previous attempt left unresolved backups, retry rollback first and block install on failure!
  if TrackedCount > 0 then
  begin
    if not RollbackTrackedBackups('', '', Dummy64, Dummy32) then
    begin
      Result := '上一次中断留下的组件备份仍无法自动还原，已阻止覆盖安装。请重启后重试。';
      Exit;
    end;
  end;
  TrackedCount := 0;

  // WIN08: Stop ONLY XingYuServer.exe / xingyu-studio.exe whose executable path is inside AppDir!
  ExtractTemporaryFile('xingyu_setup_helper.ps1');
  HelperTmp := ExpandConstant('{tmp}\xingyu_setup_helper.ps1');
  RunHelperScript(HelperTmp, 'StopProcesses', AppDir);

  Candidates[0] := AddBackslash(AppDir) + 'XingYuTSF.dll';
  Candidates[1] := AddBackslash(AppDir) + 'x86\XingYuTSF.dll';
  Candidates[2] := AddBackslash(AppDir) + 'xingyu_ffi.dll';
  Candidates[3] := AddBackslash(AppDir) + 'XingYuServer.exe';
  Stamp := GetDateTimeString('yyyymmddhhnnss', #0, #0);

  // WIN03/WIN04: Move existing binaries to tracked backups; abort & restore cleanly if ANY move fails
  // so we never register an old locked DLL!
  for I := 0 to 3 do
  begin
    TargetPath := Candidates[I];
    if FileExists(TargetPath) then
    begin
      BackupPath := TargetPath + '.xingyu_bak.' + Stamp;
      if not RenameFile(TargetPath, BackupPath) then
      begin
        if not RollbackTrackedBackups('', '', Dummy64, Dummy32) then
          Result := '无法替换正在被系统占用的组件：' + TargetPath + #13#10 +
                    '且部分备份回滚失败，请手动检查安装目录中的 .xingyu_bak.* 文件。'
        else
          Result := '无法替换正在被系统占用的组件：' + TargetPath + #13#10 +
                    '请先切换至其他输入法并关闭占用程序后重试。';
        Exit;
      end;
      TrackedTargets[TrackedCount] := TargetPath;
      TrackedBackups[TrackedCount] := BackupPath;
      TrackedCount := TrackedCount + 1;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  AppDir, HelperPath, Dll64, Dll32: String;
  Rc64, Rc32, RcTask, RcRm: Integer;
  RbOk, Restored64, Restored32, RecoveryClean: Boolean;
begin
  if CurStep = ssPostInstall then
  begin
    AppDir := ExpandConstant('{app}');
    HelperPath := AddBackslash(AppDir) + 'xingyu_setup_helper.ps1';
    Dll64 := AddBackslash(AppDir) + 'XingYuTSF.dll';
    Dll32 := AddBackslash(AppDir) + 'x86\XingYuTSF.dll';

    // WIN02: Explicitly check exit codes of BOTH x64 and x86 TSF COM registration!
    Rc64 := RunRegSvr32(ExpandConstant('{sys}'), Dll64, False);
    Rc32 := 0;
    if IsWin64 then
      Rc32 := RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, False);

    if (Rc64 <> 0) or (Rc32 <> 0) then
    begin
      // WIN04: Undo newly registered architectures, restore prior backups, and re-register ONLY restored prior DLLs!
      RecoveryClean := True;
      if Rc64 = 0 then
        if RunRegSvr32(ExpandConstant('{sys}'), Dll64, True) <> 0 then
          RecoveryClean := False;
      if IsWin64 and (Rc32 = 0) then
        if RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, True) <> 0 then
          RecoveryClean := False;

      RbOk := RollbackTrackedBackups(Dll64, Dll32, Restored64, Restored32);
      if not RbOk then
        RecoveryClean := False;

      if Restored64 then
        if RunRegSvr32(ExpandConstant('{sys}'), Dll64, False) <> 0 then
          RecoveryClean := False;
      if IsWin64 and Restored32 then
        if RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, False) <> 0 then
          RecoveryClean := False;

      if RecoveryClean then
        MsgBox(
          '注册 Windows TSF 输入法组件失败（x64=' + IntToStr(Rc64) + ', x86=' + IntToStr(Rc32) +
          '），已完整回滚并恢复原版本注册。请确保以管理员权限运行安装程序。',
          mbCriticalError, MB_OK)
      else
        MsgBox(
          '注册 Windows TSF 输入法组件失败（x64=' + IntToStr(Rc64) + ', x86=' + IntToStr(Rc32) +
          '），且自动回滚或原组件重新注册未完全成功。请重启后重新运行安装程序恢复。',
          mbCriticalError, MB_OK);
      InstallFailureCode := 1;
      Exit;
    end;

    // WIN05/WIN06: Configure or cleanly remove elevated task based on selected task, checking exit code!
    if WizardIsTaskSelected('autostart') then
    begin
      RcTask := RunHelperScript(HelperPath, 'SetupTask', AppDir);
      if RcTask <> 0 then
      begin
        MsgBox(
          '输入法组件已注册，但配置开机高权限计划任务失败（错误码 ' + IntToStr(RcTask) +
          '）。尝试以普通方式启动候选服务。',
          mbError, MB_OK);
        RunHelperScript(HelperPath, 'StartServerDirect', AppDir);
      end;
    end
    else
    begin
      RcRm := RunHelperScript(HelperPath, 'RemoveTask', '');
      if RcRm <> 0 then
      begin
        // WIN01: ssPostInstall cannot abort via Abort(); rollback newly installed components and return non-zero exit code!
        RecoveryClean := True;
        if RunRegSvr32(ExpandConstant('{sys}'), Dll64, True) <> 0 then
          RecoveryClean := False;
        if IsWin64 then
          if RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, True) <> 0 then
            RecoveryClean := False;
        RbOk := RollbackTrackedBackups(Dll64, Dll32, Restored64, Restored32);
        if not RbOk then
          RecoveryClean := False;
        if Restored64 then
          if RunRegSvr32(ExpandConstant('{sys}'), Dll64, False) <> 0 then
            RecoveryClean := False;
        if IsWin64 and Restored32 then
          if RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, False) <> 0 then
            RecoveryClean := False;
        if RecoveryClean then
          MsgBox(
            '已取消勾选开机高权限守护，但清理旧版计划任务 XingYuIME_Server 失败（错误码 ' + IntToStr(RcRm) +
            '），已完整回滚并恢复原版本。请先在任务计划程序中移除旧任务后重试。',
            mbCriticalError, MB_OK)
        else
          MsgBox(
            '已取消勾选开机高权限守护，清理旧版计划任务 XingYuIME_Server 失败（错误码 ' + IntToStr(RcRm) +
            '），且自动回滚或原组件重新注册未完全成功。请重启后手动清理任务并重装恢复。',
            mbCriticalError, MB_OK);
        InstallFailureCode := 2;
        Exit;
      end;
      RcTask := RunHelperScript(HelperPath, 'StartServerDirect', AppDir);
      if RcTask <> 0 then
        MsgBox('启动星语候选服务失败（错误码 ' + IntToStr(RcTask) + '），请稍后手动启动 XingYuServer.exe。', mbError, MB_OK);
    end;

    InstallFailureCode := 0;
    InstallCommitted := True;
    CleanupTrackedBackups();
  end;
end;

procedure DeinitializeSetup();
var
  Dummy64, Dummy32: Boolean;
begin
  // WIN03: Automatically restore prior working installation if setup aborted or failed mid-way!
  if (not InstallCommitted) and (TrackedCount > 0) then
  begin
    if not RollbackTrackedBackups('', '', Dummy64, Dummy32) then
      Log('Warning: One or more tracked backups could not be restored during rollback; retained as .xingyu_bak.*');
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  AppDir, HelperPath: String;
  Rc64, Rc32, RcRm: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    AppDir := ExpandConstant('{app}');
    HelperPath := AddBackslash(AppDir) + 'xingyu_setup_helper.ps1';

    // Stop only matching product processes inside AppDir & strictly verify scheduled task removal (WIN06)
    if FileExists(HelperPath) then
    begin
      RunHelperScript(HelperPath, 'StopProcesses', AppDir);
      RcRm := RunHelperScript(HelperPath, 'RemoveTask', '');
      if RcRm <> 0 then
      begin
        MsgBox(
          '卸载过程中移除计划任务 XingYuIME_Server 失败（错误码 ' + IntToStr(RcRm) +
          '），已中止卸载以防残留高权限任务。请以管理员权限重试。',
          mbCriticalError, MB_OK);
        Abort();
      end;
    end;

    // WIN02: Explicitly check unregistration exit codes for BOTH x64 and x86 TSF COM DLLs
    Rc64 := 0;
    Rc32 := 0;
    if FileExists(AddBackslash(AppDir) + 'XingYuTSF.dll') then
      Rc64 := RunRegSvr32(ExpandConstant('{sys}'), AddBackslash(AppDir) + 'XingYuTSF.dll', True);
    if IsWin64 and FileExists(AddBackslash(AppDir) + 'x86\XingYuTSF.dll') then
      Rc32 := RunRegSvr32(ExpandConstant('{syswow64}'), AddBackslash(AppDir) + 'x86\XingYuTSF.dll', True);

    if (Rc64 <> 0) or (Rc32 <> 0) then
      Log('Warning: TSF unregistration returned non-zero (x64=' + IntToStr(Rc64) + ', x86=' + IntToStr(Rc32) + ')');
  end;
end;
