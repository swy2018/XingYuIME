; 星语输入法 (XingYu IME) — Commercial-Grade Windows x64 + x86 WoW64 Inno Setup 6 Installer
; Hardened transactional installer:
; - WIN01/05/06/08: Uses fixed signed-ready `-File xingyu_setup_helper.ps1 -AppDir <path>` (zero inline quote injection,
;   path-verified process termination, checked scheduled-task creation/removal on autostart toggle).
; - WIN02: Explicitly checks `ResultCode = 0` for x64 + x86 `regsvr32` during both install & uninstall.
; - WIN03/04/07: Retains exact product backup filenames, aborts cleanly if a DLL cannot be moved aside,
;   rolls back automatically if install fails, and never uses broad `*.old.*` wildcards on uninstall.

#ifndef MyAppVersion
  #define MyAppVersion "1.4.7"
#endif

#ifndef MyAppNumericVersion
  #define MyAppNumericVersion "1.4.7"
#endif

#ifndef StagingDir
  #define StagingDir "..\..\..\dist-win"
#endif

#ifndef OutputDir
  #define OutputDir "..\..\..\dist-installer"
#endif

#if FileExists(StagingDir + "\assets\fonts\Twemoji.Mozilla.ttf")
  #define HasOptionalTwemoji "1"
#else
  #define HasOptionalTwemoji "0"
#endif

#define MyAppName "星语输入法 (XingYu IME)"
#define MyAppShortName "星语输入法"
#define MyAppPublisher "Wanyan Su"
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
VersionInfoDescription=星语输入法 (XingYu IME) Windows 安装程序
VersionInfoProductName=XingYu IME
VersionInfoCopyright=Copyright (c) 2026 Wanyan Su (Apache-2.0)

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
; Core 64-bit Rust FFI + Direct2D Candidate Server + Studio + Permanent TSF Shim + Versioned Hot-Swap Core
Source: "{#StagingDir}\xingyu_ffi.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\XingYuServer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\XingYuTSF.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\XingYuTSFCore.dll"; DestDir: "{app}"; DestName: "{code:GetCoreDllName}"; Flags: ignoreversion
Source: "{#StagingDir}\xingyu-studio.exe"; DestDir: "{app}"; Flags: ignoreversion
; 32-bit WoW64 TSF Shim + Versioned Hot-Swap Core for 32-bit games & legacy apps (LoL, WeChat, Steam, etc.)
Source: "{#StagingDir}\x86\XingYuTSF.dll"; DestDir: "{app}\x86"; Flags: ignoreversion
Source: "{#StagingDir}\x86\XingYuTSFCore.dll"; DestDir: "{app}\x86"; DestName: "{code:GetCoreDllName}"; Flags: ignoreversion
; Fixed PowerShell setup/uninstall helper (passed via -File to eliminate quoting/injection issues)
Source: "xingyu_setup_helper.ps1"; DestDir: "{app}"; Flags: ignoreversion
; Icon & Legal Notices (Apache-2.0 / Privacy / Third-Party Notices)
Source: "{#StagingDir}\xingyu.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\PRIVACY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StagingDir}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
; Optional private Twemoji color flag font (if staged)
Source: "{#StagingDir}\assets\fonts\Twemoji.Mozilla.ttf"; DestDir: "{app}\assets\fonts"; Flags: ignoreversion skipifsourcedoesntexist
; Built-in Track A monolingual voice models (ZH/EN/JA) + SHA-256-verified sherpa-onnx runtime (REQUIRED — CI01)
Source: "{#StagingDir}\voice_builtin\*"; DestDir: "{app}\voice_builtin"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\星语设置中心 (XingYu Studio)"; Filename: "{app}\{#MyAppStudioExe}"; IconFilename: "{app}\xingyu.ico"; Tasks: startmenu
Name: "{group}\隐私政策 (PRIVACY)"; Filename: "{app}\PRIVACY.md"; Tasks: startmenu
Name: "{group}\卸载星语输入法"; Filename: "{uninstallexe}"; Tasks: startmenu
Name: "{autodesktop}\星语设置中心"; Filename: "{app}\{#MyAppStudioExe}"; IconFilename: "{app}\xingyu.ico"; Tasks: desktopicon

[Run]
; Optional launch of XingYu Studio on finish page (non-elevated as original user; blocked if install rolled back)
Filename: "{app}\{#MyAppStudioExe}"; WorkingDir: "{app}"; Description: "{cm:LaunchStudio}"; Flags: nowait postinstall skipifsilent runasoriginaluser; Check: CanLaunchPostInstall

[UninstallDelete]
; WIN07 + WIN03-G: Clean up ONLY exact product backup & versioned core filenames; NEVER touch %APPDATA%\XingYuIME!
Type: files; Name: "{app}\XingYuTSF.dll.xingyu_bak.*"
Type: files; Name: "{app}\x86\XingYuTSF.dll.xingyu_bak.*"
Type: files; Name: "{app}\XingYuTSFCore*.dll"
Type: files; Name: "{app}\x86\XingYuTSFCore*.dll"
Type: files; Name: "{app}\XingYuTSFCore.active"
Type: files; Name: "{app}\x86\XingYuTSFCore.active"
Type: files; Name: "{app}\XingYuTSFCore.active.xingyu_bak.*"
Type: files; Name: "{app}\x86\XingYuTSFCore.active.xingyu_bak.*"
Type: files; Name: "{app}\xingyu_ffi.dll.xingyu_bak.*"
Type: files; Name: "{app}\XingYuServer.exe.xingyu_bak.*"
Type: files; Name: "{app}\xingyu-studio.exe.xingyu_bak.*"
Type: files; Name: "{app}\xingyu_setup_helper.ps1.xingyu_bak.*"
Type: files; Name: "{app}\xingyu.ico.xingyu_bak.*"
Type: files; Name: "{app}\LICENSE.xingyu_bak.*"
Type: files; Name: "{app}\PRIVACY.md.xingyu_bak.*"
Type: files; Name: "{app}\THIRD_PARTY_NOTICES.md.xingyu_bak.*"
Type: files; Name: "{app}\assets\fonts\Twemoji.Mozilla.ttf.xingyu_bak.*"
Type: filesandordirs; Name: "{app}\voice_builtin"
Type: filesandordirs; Name: "{app}\voice_builtin.xingyu_bak.*"
Type: files; Name: "{app}\.xingyu_install.lock"

[Code]
const
  MOVEFILE_REPLACE_EXISTING = 1;
  MOVEFILE_DELAY_UNTIL_REBOOT = 4;
  CREATE_NO_WINDOW = $08000000;
  STARTF_USESHOWWINDOW = $00000001;
  WAIT_OBJECT_0 = $00000000;
  WAIT_TIMEOUT = $00000102;

type
  TXingYuFileTime = record
    dwLowDateTime: DWORD;
    dwHighDateTime: DWORD;
  end;

  TXingYuStartupInfoW = record
    cb: DWORD;
    lpReserved: DWORD;
    lpDesktop: DWORD;
    lpTitle: DWORD;
    dwX: DWORD;
    dwY: DWORD;
    dwXSize: DWORD;
    dwYSize: DWORD;
    dwXCountChars: DWORD;
    dwYCountChars: DWORD;
    dwFillAttribute: DWORD;
    dwFlags: DWORD;
    wShowWindow: Word;
    cbReserved2: Word;
    lpReserved2: DWORD;
    hStdInput: THandle;
    hStdOutput: THandle;
    hStdError: THandle;
  end;

  TXingYuProcessInformation = record
    hProcess: THandle;
    hThread: THandle;
    dwProcessId: DWORD;
    dwThreadId: DWORD;
  end;

function MoveFileExW(lpExistingFileName, lpNewFileName: String; dwFlags: DWORD): BOOL;
  external 'MoveFileExW@kernel32.dll stdcall';
function GetCurrentProcess: THandle;
  external 'GetCurrentProcess@kernel32.dll stdcall';
function GetCurrentProcessId: DWORD;
  external 'GetCurrentProcessId@kernel32.dll stdcall';
function GetProcessTimes(
  hProcess: THandle;
  var lpCreationTime, lpExitTime, lpKernelTime, lpUserTime: TXingYuFileTime
): BOOL;
  external 'GetProcessTimes@kernel32.dll stdcall';
function CreateProcessW(
  lpApplicationName: String;
  lpCommandLine: String;
  lpProcessAttributes: DWORD;
  lpThreadAttributes: DWORD;
  bInheritHandles: BOOL;
  dwCreationFlags: DWORD;
  lpEnvironment: DWORD;
  lpCurrentDirectory: DWORD;
  var lpStartupInfo: TXingYuStartupInfoW;
  var lpProcessInformation: TXingYuProcessInformation
): BOOL;
  external 'CreateProcessW@kernel32.dll stdcall';
function WaitForSingleObject(hHandle: THandle; dwMilliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function TerminateProcess(hProcess: THandle; uExitCode: UINT): BOOL;
  external 'TerminateProcess@kernel32.dll stdcall';
function GetExitCodeProcess(hProcess: THandle; var lpExitCode: DWORD): BOOL;
  external 'GetExitCodeProcess@kernel32.dll stdcall';
function CloseHandle(hObject: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

var
  TrackedTargets: array[0..15] of String;
  TrackedBackups: array[0..15] of String;
  TrackedHashes: array[0..15] of String;
  TrackedExisted: array[0..15] of Boolean;
  TrackedCopyOnly: array[0..15] of Boolean;
  TrackedVersionedCore: array[0..15] of Boolean;
  TrackedRestorePendingVerify: array[0..15] of Boolean;
  TrackedCount: Integer;
  NewCoreDllName: String;
  CoreDeploySeq: Integer;
  RollbackAsideSeq: Integer;
  OldDll64Hash: String;
  OldDll32Hash: String;
  HadOldDll64: Boolean;
  HadOldDll32: Boolean;
  OldDll64Verified: Boolean;
  OldDll32Verified: Boolean;
  InstallCommitted: Boolean;
  InstallFailureCode: Integer;
  RollbackCleanResult: Boolean;
  InstallLockPath: String;
  TrackedAppDir: String;
  TrackedHelperTmp: String;
  TaskBackupFile: String;
  VoiceBuiltinDir: String;
  VoiceBuiltinBackupDir: String;
  VoiceBuiltinTracked: Boolean;
  VoiceBuiltinExisted: Boolean;
  TaskBackedUp: Boolean;
  TaskModified: Boolean;
  PrevServerNeedsRestart: Boolean;
  InitialStopConfirmed: Boolean;
  // WIN02-B / WIN03-D/E/F/G/H: Independent transaction state covering ALL files, partial registrations,
  // task definitions, and server launches across BOTH fresh installs AND upgrades!
  AttemptedRegX64: Boolean;
  AttemptedRegX86: Boolean;
  RegisteredNewX64: Boolean;
  RegisteredNewX86: Boolean;
  UnregisteredOldX64: Boolean;
  UnregisteredOldX86: Boolean;
  StartedNewServer: Boolean;
  WasUpgradeInstall: Boolean;

function SanitizeCoreTag(const S: String): String;
var
  I: Integer;
  Ch: Char;
begin
  Result := '';
  for I := 1 to Length(S) do
  begin
    Ch := S[I];
    if ((Ch >= 'A') and (Ch <= 'Z')) or
       ((Ch >= 'a') and (Ch <= 'z')) or
       ((Ch >= '0') and (Ch <= '9')) or
       (Ch = '.') or (Ch = '_') or (Ch = '-') then
      Result := Result + Ch
    else
      Result := Result + '_';
  end;
  if Result = '' then
    Result := '0';
end;

function BuildVersionedCoreDllName(const Stamp: String): String;
begin
  CoreDeploySeq := CoreDeploySeq + 1;
  Result := 'XingYuTSFCore_' + SanitizeCoreTag('{#MyAppVersion}') + '_' + Stamp + '_' + IntToStr(CoreDeploySeq) + '.dll';
end;

function GetCoreDllName(Param: String): String;
begin
  if NewCoreDllName = '' then
    NewCoreDllName := BuildVersionedCoreDllName(GetDateTimeString('yyyymmddhhnnss', #0, #0));
  Result := NewCoreDllName;
end;

function WriteCoreActivePointerAtomic(const ActivePath, CoreName: String): Boolean;
var
  TmpPath: String;
  Attempt: Integer;
begin
  Result := False;
  if (ActivePath = '') or (CoreName = '') then
    Exit;
  TmpPath := ActivePath + '.tmp.' + IntToStr(GetCurrentProcessId());
  for Attempt := 1 to 5 do
  begin
    if SaveStringToFile(TmpPath, CoreName + #13#10, False) then
    begin
      if MoveFileExW(TmpPath, ActivePath, MOVEFILE_REPLACE_EXISTING) then
      begin
        Result := True;
        Exit;
      end;
      DeleteFile(TmpPath);
    end;
    Sleep(15);
  end;
  Log('ERROR: Failed to atomically write core pointer file: ' + ActivePath);
end;

procedure CleanupStaleCoreDllsInDir(const DirPath, ActiveCoreName: String);
var
  FindRec: TFindRec;
  FullPath: String;
begin
  if (DirPath = '') or (not DirExists(DirPath)) then
    Exit;
  if FindFirst(AddBackslash(DirPath) + 'XingYuTSFCore*.dll', FindRec) then
  begin
    try
      repeat
        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) = 0 then
        begin
          if CompareText(FindRec.Name, ActiveCoreName) <> 0 then
          begin
            FullPath := AddBackslash(DirPath) + FindRec.Name;
            if not DeleteFile(FullPath) then
              MoveFileExW(FullPath, '', MOVEFILE_DELAY_UNTIL_REBOOT);
          end;
        end;
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
end;

function TryComputeFileSha256(const FilePath: String; var OutSha: String): Boolean;
begin
  Result := False;
  OutSha := '';
  if not FileExists(FilePath) then
    Exit;
  try
    OutSha := GetSHA256OfFile(FilePath);
    Result := (Length(OutSha) = 64);
  except
    Result := False;
    OutSha := '';
  end;
end;

// WIN01-A / WIN01-B / WIN04: Write installer PID + CreationTime into .xingyu_install.lock so BOTH TSF and
// XingYuServer.exe itself honor the lock throughout install/rollback; set AllowElevated=True ONLY immediately
// before authorized elevated SetupTask / StartServerDirect / RestartRestoredServer launch!
function AcquireOrRenewInstallLockEx(const AppDir: String; const AllowElevated: Boolean): Boolean;
var
  LockPath, TmpPath, Payload: String;
  Pid: DWORD;
  Ct, Ex, Kr, Us: TXingYuFileTime;
  Attempt: Integer;
begin
  Result := True;
  if (AppDir = '') or (not DirExists(AppDir)) then
    Exit;
  LockPath := AddBackslash(AppDir) + '.xingyu_install.lock';
  TmpPath := LockPath + '.tmp.' + IntToStr(GetCurrentProcessId());
  Pid := GetCurrentProcessId();
  Payload := 'pid=' + IntToStr(Pid);
  if GetProcessTimes(GetCurrentProcess(), Ct, Ex, Kr, Us) then
    Payload := Payload + ';ct=' + Format('%u:%u', [Ct.dwHighDateTime, Ct.dwLowDateTime]);
  if AllowElevated then
    Payload := Payload + ';allow_elevated=1';
  Payload := Payload + ';ts=' + GetDateTimeString('yyyymmddhhnnss', #0, #0);
  // A6: Atomic write via temp file + MoveFileExW(MOVEFILE_REPLACE_EXISTING) avoids SaveStringToFile sharing contention!
  Result := False;
  for Attempt := 1 to 5 do
  begin
    if SaveStringToFile(TmpPath, Payload, False) then
    begin
      if MoveFileExW(TmpPath, LockPath, MOVEFILE_REPLACE_EXISTING) then
      begin
        InstallLockPath := LockPath;
        Result := True;
        Exit;
      end;
      DeleteFile(TmpPath);
    end;
    Sleep(15);
  end;
  Log('ERROR: Failed to atomically update install lock file: ' + LockPath);
end;

function AcquireOrRenewInstallLock(const AppDir: String): Boolean;
begin
  Result := AcquireOrRenewInstallLockEx(AppDir, False);
end;

procedure ReleaseInstallLock();
begin
  if (InstallLockPath <> '') and FileExists(InstallLockPath) then
    DeleteFile(InstallLockPath);
  InstallLockPath := '';
end;

function GetCustomSetupExitCode: Integer;
begin
  Result := InstallFailureCode;
end;

function CanLaunchPostInstall: Boolean;
begin
  Result := (InstallFailureCode = 0) and InstallCommitted;
end;

// WIN03-C1/C2/C3 + WIN03-E: Direct Win32 CreateProcessW + 25s hard WaitForSingleObject timeout covering the ENTIRE
// lifecycle (startup + execution), with exact Win32 path quoting (no nested PowerShell Start-Process wrapper!).
function RunHelperScriptEx(const ScriptPath, ActionName, AppDir, TaskBackupPath: String): Integer;
var
  PsExe, CleanScript, CleanApp, CleanTaskBak, CmdLine: String;
  SI: TXingYuStartupInfoW;
  PI: TXingYuProcessInformation;
  WaitRc, ExitCode: DWORD;
begin
  Result := -1;
  if (ScriptPath = '') or (not FileExists(ScriptPath)) then
  begin
    Result := -2;
    Exit;
  end;
  PsExe := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
  CleanScript := RemoveBackslashUnlessRoot(ScriptPath);
  CmdLine := '"' + PsExe + '" -NoProfile -ExecutionPolicy Bypass -File "' + CleanScript + '" -Action ' + ActionName;
  if AppDir <> '' then
  begin
    CleanApp := RemoveBackslashUnlessRoot(AppDir);
    CmdLine := CmdLine + ' -AppDir "' + CleanApp + '"';
  end;
  if TaskBackupPath <> '' then
  begin
    CleanTaskBak := RemoveBackslashUnlessRoot(TaskBackupPath);
    CmdLine := CmdLine + ' -TaskBackupPath "' + CleanTaskBak + '"';
  end;

  SI.cb := SizeOf(SI);
  SI.lpReserved := 0;
  SI.lpDesktop := 0;
  SI.lpTitle := 0;
  SI.dwX := 0;
  SI.dwY := 0;
  SI.dwXSize := 0;
  SI.dwYSize := 0;
  SI.dwXCountChars := 0;
  SI.dwYCountChars := 0;
  SI.dwFillAttribute := 0;
  SI.dwFlags := STARTF_USESHOWWINDOW;
  SI.wShowWindow := SW_HIDE;
  SI.cbReserved2 := 0;
  SI.lpReserved2 := 0;
  SI.hStdInput := 0;
  SI.hStdOutput := 0;
  SI.hStdError := 0;
  PI.hProcess := 0;
  PI.hThread := 0;
  PI.dwProcessId := 0;
  PI.dwThreadId := 0;

  if not CreateProcessW(PsExe, CmdLine, 0, 0, False, CREATE_NO_WINDOW, 0, 0, SI, PI) then
  begin
    Log('ERROR: CreateProcessW failed for helper action ' + ActionName);
    Result := -3;
    Exit;
  end;

  try
    // WIN03-J: 45s outer ceiling accommodates 20s cold-start pipe readiness + PowerShell/task overhead without premature kill.
    WaitRc := WaitForSingleObject(PI.hProcess, 45000);
    if WaitRc = WAIT_OBJECT_0 then
    begin
      ExitCode := 1;
      if GetExitCodeProcess(PI.hProcess, ExitCode) then
        Result := Integer(ExitCode)
      else
        Result := -4;
    end
    else if WaitRc = WAIT_TIMEOUT then
    begin
      Log('ERROR: Helper action timed out after 45s: ' + ActionName);
      TerminateProcess(PI.hProcess, 124);
      WaitForSingleObject(PI.hProcess, 2000);
      Result := 124;
    end
    else
    begin
      TerminateProcess(PI.hProcess, 125);
      Result := -5;
    end;
  finally
    CloseHandle(PI.hThread);
    CloseHandle(PI.hProcess);
  end;
end;

function RunHelperScript(const ScriptPath, ActionName, AppDir: String): Integer;
begin
  Result := RunHelperScriptEx(ScriptPath, ActionName, AppDir, '');
end;

// WIN01-A / WIN02-B / WIN04: Renew strict install lock (blocking ALL server respawns) and verify zero running processes!
function EnsureProcessesStoppedEx(const HelperScript, AppDir: String; const ForceUnreachable: Boolean; var OutCode: Integer): Boolean;
begin
  if not AcquireOrRenewInstallLockEx(AppDir, False) then
  begin
    OutCode := -6;
    Result := False;
    Exit;
  end;
  if (HelperScript = '') or (not FileExists(HelperScript)) or (AppDir = '') then
  begin
    OutCode := -2;
    Result := False;
    Exit;
  end;
  if ForceUnreachable then
    OutCode := RunHelperScript(HelperScript, 'StopProcessesForce', AppDir)
  else
    OutCode := RunHelperScript(HelperScript, 'StopProcesses', AppDir);
  Result := (OutCode = 0);
end;

function EnsureProcessesStopped(const HelperScript, AppDir: String; var OutCode: Integer): Boolean;
begin
  Result := EnsureProcessesStoppedEx(HelperScript, AppDir, False, OutCode);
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

function RollbackTrackedBackups(const Dll64, Dll32: String; const AllowRestore64, AllowRestore32: Boolean; var Restored64, Restored32: Boolean): Boolean;
var
  I, Remaining: Integer;
  Ok, DelOk, SkipForReg, RenamedBack: Boolean;
  VerifySha, AsidePath: String;
  RemTargets: array[0..15] of String;
  RemBackups: array[0..15] of String;
  RemHashes: array[0..15] of String;
  RemExisted: array[0..15] of Boolean;
  RemCopyOnly: array[0..15] of Boolean;
  RemVersionedCore: array[0..15] of Boolean;
  RemPendingVerify: array[0..15] of Boolean;
begin
  Result := True;
  Restored64 := False;
  Restored32 := False;
  Remaining := 0;
  // WIN03-F / WIN03-G / B3: Roll back tracked files ONLY per-arch after new DLL unregistration succeeded,
  // using atomic MoveFileExW for CopyOnly (.active) files, rename-aside + delete-on-reboot for locked new DLLs,
  // and delete-on-reboot for locked newly-deployed versioned Core DLLs so RestartRestoredServer ALWAYS runs!
  for I := TrackedCount - 1 downto 0 do
  begin
    Ok := False;
    RenamedBack := TrackedRestorePendingVerify[I];
    SkipForReg := ((Dll64 <> '') and (CompareText(TrackedTargets[I], Dll64) = 0) and (not AllowRestore64)) or
                  ((Dll32 <> '') and (CompareText(TrackedTargets[I], Dll32) = 0) and (not AllowRestore32));
    if SkipForReg then
    begin
      Ok := False;
    end
    else if TrackedExisted[I] then
    begin
      if RenamedBack then
      begin
        Ok := FileExists(TrackedTargets[I]) and
              TryComputeFileSha256(TrackedTargets[I], VerifySha) and
              (TrackedHashes[I] <> '') and (CompareText(VerifySha, TrackedHashes[I]) = 0);
      end
      else if (TrackedBackups[I] <> '') and FileExists(TrackedBackups[I]) and
              TryComputeFileSha256(TrackedBackups[I], VerifySha) and
              (TrackedHashes[I] <> '') and (CompareText(VerifySha, TrackedHashes[I]) = 0) then
      begin
        if TrackedCopyOnly[I] then
        begin
          // B3: Atomic replacement avoids any missing-.active window during rollback!
          if MoveFileExW(TrackedBackups[I], TrackedTargets[I], MOVEFILE_REPLACE_EXISTING) then
          if not FileExists(TrackedBackups[I]) then
          begin
            RenamedBack := True;
            Ok := FileExists(TrackedTargets[I]) and
                  TryComputeFileSha256(TrackedTargets[I], VerifySha) and
                  (CompareText(VerifySha, TrackedHashes[I]) = 0);
          end;
        end
        else
        begin
          DelOk := True;
          if FileExists(TrackedTargets[I]) then
          begin
            DelOk := DeleteFile(TrackedTargets[I]);
            if not DelOk then
            begin
              // B3: If a running app mapped the new DLL during ssPostInstall, rename it aside & schedule reboot delete
              // so the verified pre-upgrade backup can immediately move back into place!
              RollbackAsideSeq := RollbackAsideSeq + 1;
              AsidePath := TrackedTargets[I] + '.xingyu_bak.rb_' + IntToStr(GetCurrentProcessId()) + '_' + IntToStr(RollbackAsideSeq);
              if RenameFile(TrackedTargets[I], AsidePath) then
              begin
                MoveFileExW(AsidePath, '', MOVEFILE_DELAY_UNTIL_REBOOT);
                DelOk := True;
              end;
            end;
          end;
          if DelOk and RenameFile(TrackedBackups[I], TrackedTargets[I]) and (not FileExists(TrackedBackups[I])) then
          begin
            RenamedBack := True;
            Ok := FileExists(TrackedTargets[I]) and
                  TryComputeFileSha256(TrackedTargets[I], VerifySha) and
                  (CompareText(VerifySha, TrackedHashes[I]) = 0);
          end;
        end;
      end;
      if Ok then
      begin
        if (Dll64 <> '') and (CompareText(TrackedTargets[I], Dll64) = 0) then
        begin
          Restored64 := True;
          OldDll64Verified := True;
        end
        else if (Dll32 <> '') and (CompareText(TrackedTargets[I], Dll32) = 0) then
        begin
          Restored32 := True;
          OldDll32Verified := True;
        end;
      end;
    end
    else
    begin
      if FileExists(TrackedTargets[I]) then
      begin
        Ok := DeleteFile(TrackedTargets[I]) and (not FileExists(TrackedTargets[I]));
        if (not Ok) and TrackedVersionedCore[I] then
        begin
          // B3: .active was already atomically rolled back (higher index processed first); if a running app
          // mapped the new versioned Core DLL during ssPostInstall, schedule reboot delete and allow rollback
          // to complete so RestartRestoredServer restarts the old server and hot-swaps apps back cleanly!
          MoveFileExW(TrackedTargets[I], '', MOVEFILE_DELAY_UNTIL_REBOOT);
          Ok := True;
        end;
      end
      else
        Ok := True;
    end;
    if not Ok then
    begin
      Result := False;
      RemTargets[Remaining] := TrackedTargets[I];
      RemBackups[Remaining] := TrackedBackups[I];
      RemHashes[Remaining] := TrackedHashes[I];
      RemExisted[Remaining] := TrackedExisted[I];
      RemCopyOnly[Remaining] := TrackedCopyOnly[I];
      RemVersionedCore[Remaining] := TrackedVersionedCore[I];
      RemPendingVerify[Remaining] := RenamedBack;
      Remaining := Remaining + 1;
    end;
  end;
  for I := 0 to Remaining - 1 do
  begin
    TrackedTargets[I] := RemTargets[I];
    TrackedBackups[I] := RemBackups[I];
    TrackedHashes[I] := RemHashes[I];
    TrackedExisted[I] := RemExisted[I];
    TrackedCopyOnly[I] := RemCopyOnly[I];
    TrackedVersionedCore[I] := RemVersionedCore[I];
    TrackedRestorePendingVerify[I] := RemPendingVerify[I];
  end;
  TrackedCount := Remaining;
end;

// WIN01: Unified idempotent rollback for the built-in voice directory backup so every early failure
// path in PrepareToInstall and RollbackInstallationState restores VoiceBuiltinDir cleanly without
// clobbering an earlier backup on retry!
function RollbackVoiceBuiltinBackup(): Boolean;
begin
  Result := True;
  if not VoiceBuiltinTracked then
    Exit;
  if DirExists(VoiceBuiltinDir) then
    DelTree(VoiceBuiltinDir, True, True, True);
  if VoiceBuiltinExisted and (VoiceBuiltinBackupDir <> '') and DirExists(VoiceBuiltinBackupDir) then
  begin
    if RenameFile(VoiceBuiltinBackupDir, VoiceBuiltinDir) then
    begin
      VoiceBuiltinTracked := False;
      VoiceBuiltinExisted := False;
      VoiceBuiltinBackupDir := '';
    end
    else
      Result := False;
  end
  else if not DirExists(VoiceBuiltinDir) then
  begin
    VoiceBuiltinTracked := False;
    VoiceBuiltinExisted := False;
    VoiceBuiltinBackupDir := '';
  end
  else
    Result := False;
end;

// WIN02-B / WIN03-D/E/F/G/H: Unified idempotent transactional rollback covering BOTH fresh installs AND upgrades!
function RollbackInstallationState(const HelperScript, AppDir: String): Boolean;
var
  Dll64, Dll32, ActiveHelper, VerifySha: String;
  RcStop: Integer;
  StopOk, RbOk, Allow64, Allow32, Restored64, Restored32: Boolean;
begin
  Result := True;
  if AppDir = '' then
    Exit;
  Dll64 := AddBackslash(AppDir) + 'XingYuTSF.dll';
  Dll32 := AddBackslash(AppDir) + 'x86\XingYuTSF.dll';

  // Prefer {tmp} helper so rolling back {app}\xingyu_setup_helper.ps1 never collides with running script!
  ActiveHelper := TrackedHelperTmp;
  if (ActiveHelper = '') or (not FileExists(ActiveHelper)) then
    ActiveHelper := HelperScript;

  // A1: Pass InitialStopConfirmed (NEVER hardcoded True!) so if PrepareToInstall aborted to protect unflushed
  // user_freq, DeinitializeSetup rollback will NEVER force-kill the live pre-upgrade server!
  StopOk := EnsureProcessesStoppedEx(ActiveHelper, AppDir, InitialStopConfirmed, RcStop);
  if StopOk then
    // WIN03-H: Clear StartedNewServer once confirmed exited so DeinitializeSetup never re-runs rollback redundantly!
    StartedNewServer := False
  else
    Result := False;

  // WIN03-E: Restore exact prior scheduled task XML (whether previously present or absent, and whether autostart was checked or unchecked!)
  if TaskModified then
  begin
    if (ActiveHelper <> '') and FileExists(ActiveHelper) and TaskBackedUp and (TaskBackupFile <> '') and FileExists(TaskBackupFile) then
    begin
      if RunHelperScriptEx(ActiveHelper, 'RestoreTask', '', TaskBackupFile) = 0 then
        TaskModified := False
      else
        Result := False;
    end
    else
      Result := False;
  end;

  // WIN03-F: Clean up ANY attempted registration (including partial failed DllRegisterServer!) per-arch BEFORE
  // allowing that arch's old DLL backup to overwrite the new DLL (so retries never unregister the restored old DLL!).
  // Only mark UnregisteredOldX64/X86 when that arch ACTUALLY had a pre-upgrade DLL (HadOldDll64/32)!
  if AttemptedRegX64 or RegisteredNewX64 then
  begin
    if FileExists(Dll64) and (RunRegSvr32(ExpandConstant('{sys}'), Dll64, True) = 0) then
    begin
      AttemptedRegX64 := False;
      RegisteredNewX64 := False;
      if WasUpgradeInstall and HadOldDll64 then
        UnregisteredOldX64 := True;
    end
    else
      Result := False;
  end;
  if IsWin64 and (AttemptedRegX86 or RegisteredNewX86) then
  begin
    if FileExists(Dll32) and (RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, True) = 0) then
    begin
      AttemptedRegX86 := False;
      RegisteredNewX86 := False;
      if WasUpgradeInstall and HadOldDll32 then
        UnregisteredOldX86 := True;
    end
    else
      Result := False;
  end;

  Allow64 := (not AttemptedRegX64) and (not RegisteredNewX64);
  Allow32 := (not AttemptedRegX86) and (not RegisteredNewX86);
  Restored64 := False;
  Restored32 := False;
  // CI04 + WIN01: Roll back built-in voice directory cleanly (remove partial new dir and restore previous backup if upgrade!)
  if StopOk and VoiceBuiltinTracked then
  begin
    if not RollbackVoiceBuiltinBackup() then
      Result := False;
  end
  else if VoiceBuiltinTracked then
  begin
    Result := False;
  end;

  if StopOk and (TrackedCount > 0) then
  begin
    RbOk := RollbackTrackedBackups(Dll64, Dll32, Allow64, Allow32, Restored64, Restored32);
    if not RbOk then
      Result := False;
  end
  else if TrackedCount > 0 then
  begin
    Result := False;
  end;

  // WIN02-B / WIN03-F: Re-register ONLY verified-old DLLs whose SHA-256 strictly matches the pre-upgrade old DLL!
  if StopOk then
  begin
    if Allow64 and (Restored64 or (UnregisteredOldX64 and OldDll64Verified)) and
       (OldDll64Hash <> '') and TryComputeFileSha256(Dll64, VerifySha) and (CompareText(VerifySha, OldDll64Hash) = 0) then
    begin
      if RunRegSvr32(ExpandConstant('{sys}'), Dll64, False) = 0 then
        UnregisteredOldX64 := False
      else
        Result := False;
    end
    else if UnregisteredOldX64 then
      Result := False;

    if IsWin64 and Allow32 and (Restored32 or (UnregisteredOldX86 and OldDll32Verified)) and
       (OldDll32Hash <> '') and TryComputeFileSha256(Dll32, VerifySha) and (CompareText(VerifySha, OldDll32Hash) = 0) then
    begin
      if RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, False) = 0 then
        UnregisteredOldX86 := False
      else
        Result := False;
    end
    else if IsWin64 and UnregisteredOldX86 then
      Result := False;

    if TrackedCount = 0 then
    begin
      // On fresh install rollback, remove empty subdirs best-effort after all files are verified deleted
      if not WasUpgradeInstall then
      begin
        RemoveDir(AddBackslash(AppDir) + 'x86');
        RemoveDir(AddBackslash(AppDir) + 'assets\fonts');
        RemoveDir(AddBackslash(AppDir) + 'assets');
      end;
      // WIN03-E: After ALL old files, old DLL registrations, and old task XML are cleanly restored,
      // restart the prior running task/server if it was active before the failed upgrade!
      if WasUpgradeInstall and TaskBackedUp and PrevServerNeedsRestart and
         (not TaskModified) and (not UnregisteredOldX64) and (not UnregisteredOldX86) then
      begin
        if (ActiveHelper <> '') and FileExists(ActiveHelper) and (TaskBackupFile <> '') and FileExists(TaskBackupFile) then
        begin
          // A6: Require atomic allow_elevated=1 lock update BEFORE RestartRestoredServer, and revert to False on failure!
          if not AcquireOrRenewInstallLockEx(AppDir, True) then
          begin
            Result := False;
          end
          else if RunHelperScriptEx(ActiveHelper, 'RestartRestoredServer', AppDir, TaskBackupFile) = 0 then
          begin
            PrevServerNeedsRestart := False;
            TaskBackedUp := False;
            WasUpgradeInstall := False;
            HadOldDll64 := False;
            HadOldDll32 := False;
          end
          else
          begin
            AcquireOrRenewInstallLockEx(AppDir, False);
            Result := False;
          end;
        end
        else
          Result := False;
      end
      else if (not WasUpgradeInstall) and (not TaskModified) then
      begin
        TaskBackedUp := False;
      end;
    end;
  end;
end;

procedure CleanupTrackedBackups();
var
  I: Integer;
begin
  for I := 0 to TrackedCount - 1 do
  begin
    if TrackedExisted[I] and (TrackedBackups[I] <> '') and FileExists(TrackedBackups[I]) then
    begin
      if not DeleteFile(TrackedBackups[I]) then
        MoveFileExW(TrackedBackups[I], '', MOVEFILE_DELAY_UNTIL_REBOOT);
    end;
  end;
  TrackedCount := 0;
  // CI04: Remove prior voice_builtin backup directory once upgrade is committed
  if VoiceBuiltinExisted and (VoiceBuiltinBackupDir <> '') and DirExists(VoiceBuiltinBackupDir) then
  begin
    if not DelTree(VoiceBuiltinBackupDir, True, True, True) then
      MoveFileExW(VoiceBuiltinBackupDir, '', MOVEFILE_DELAY_UNTIL_REBOOT);
  end;
  VoiceBuiltinTracked := False;
  VoiceBuiltinExisted := False;
  VoiceBuiltinBackupDir := '';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  AppDir, HelperTmp, Stamp, TargetPath, BackupPath, OrigSha, BakSha: String;
  Candidates: array[0..15] of String;
  CopyOnlyBackup: array[0..15] of Boolean;
  IsVersionedCore: array[0..15] of Boolean;
  I, CandCount, RcStop, RcBak: Integer;
  BackupOk, Dummy64, Dummy32, RbFilesOk, RbVoiceOk: Boolean;
begin
  Result := '';
  InstallCommitted := False;
  InstallFailureCode := 0;
  RollbackCleanResult := False;
  AttemptedRegX64 := False;
  AttemptedRegX86 := False;
  RegisteredNewX64 := False;
  RegisteredNewX86 := False;
  UnregisteredOldX64 := False;
  UnregisteredOldX86 := False;
  TaskModified := False;
  StartedNewServer := False;
  AppDir := ExpandConstant('{app}');
  TrackedAppDir := AppDir;

  // WIN01-A: Acquire install lock and abort upgrade if lock file cannot be created in an existing AppDir!
  if not AcquireOrRenewInstallLock(AppDir) then
  begin
    Result := '无法在安装目录创建升级锁文件（.xingyu_install.lock），已中止覆盖安装以防组件损坏。请检查管理员权限后重试。';
    Exit;
  end;

  ExtractTemporaryFile('xingyu_setup_helper.ps1');
  HelperTmp := ExpandConstant('{tmp}\xingyu_setup_helper.ps1');
  TrackedHelperTmp := HelperTmp;
  if TaskBackupFile = '' then
    TaskBackupFile := ExpandConstant('{tmp}\xingyu_task_backup.xml');

  // WIN03-E: Capture initial WasUpgradeInstall, HadOldDll64/32, and pre-upgrade task/running snapshot ONCE!
  // On retry after an earlier failure, NEVER overwrite WasUpgradeInstall or re-run BackupTask after old server
  // was already stopped; abort immediately if the original snapshot file disappeared!
  if TaskBackedUp then
  begin
    if (TaskBackupFile = '') or (not FileExists(TaskBackupFile)) then
    begin
      if (TrackedCount = 0) and (not VoiceBuiltinTracked) then
        ReleaseInstallLock();
      Result := '安装前采集的计划任务与运行状态原始快照已丢失，为防止破坏回滚状态已中止重试。请重新启动安装程序。';
      Exit;
    end;
  end
  else
  begin
    WasUpgradeInstall := FileExists(AddBackslash(AppDir) + 'XingYuTSF.dll') or
                         FileExists(AddBackslash(AppDir) + 'XingYuServer.exe');
    HadOldDll64 := FileExists(AddBackslash(AppDir) + 'XingYuTSF.dll');
    HadOldDll32 := FileExists(AddBackslash(AppDir) + 'x86\XingYuTSF.dll');
    OldDll64Hash := '';
    OldDll32Hash := '';
    OldDll64Verified := False;
    OldDll32Verified := False;
    RcBak := RunHelperScriptEx(HelperTmp, 'BackupTask', AppDir, TaskBackupFile);
    if RcBak <> 0 then
    begin
      ReleaseInstallLock();
      Result := '安装前备份现有计划任务与运行状态失败（错误码 ' + IntToStr(RcBak) + '），已中止安装以保证可逆性。请检查任务计划程序状态后重试。';
      Exit;
    end;
    TaskBackedUp := True;
    InitialStopConfirmed := False;
    PrevServerNeedsRestart := False;
  end;

  // WIN02-B + A1: Stop processes cleanly BEFORE arming InitialStopConfirmed or PrevServerNeedsRestart!
  if not EnsureProcessesStopped(HelperTmp, AppDir, RcStop) then
  begin
    InitialStopConfirmed := False;
    if (TrackedCount = 0) and (not VoiceBuiltinTracked) then
      ReleaseInstallLock();
    Result := '未能停止旧版星语服务进程（错误码 ' + IntToStr(RcStop) +
              '），为防止覆盖损坏已中止安装。请先关闭星语设置中心并切换至其他输入法后重试。';
    Exit;
  end;
  InitialStopConfirmed := True;
  PrevServerNeedsRestart := WasUpgradeInstall;

  if TrackedCount > 0 then
  begin
    if not RollbackTrackedBackups('', '', True, True, Dummy64, Dummy32) then
    begin
      // WIN01-B: Keep lock held while unresolved backups remain so DeinitializeSetup can safely retry!
      Result := '上一次中断留下的组件备份仍无法自动还原，已阻止覆盖安装。请重启后重试。';
      Exit;
    end;
  end;
  TrackedCount := 0;

  // WIN01: Restore any unresolved voice_builtin backup from a prior PrepareToInstall failure BEFORE
  // assigning a new VoiceBuiltinBackupDir, preventing backup pointer clobbering on retry!
  if VoiceBuiltinTracked then
  begin
    if not RollbackVoiceBuiltinBackup() then
    begin
      Result := '上一次中断留下的内置语音资源备份仍无法自动还原，已阻止覆盖安装。请重启后重试。';
      Exit;
    end;
  end;

  Stamp := GetDateTimeString('yyyymmddhhnnss', #0, #0);
  NewCoreDllName := BuildVersionedCoreDllName(Stamp);

  // CI04: Atomically back up existing voice_builtin directory before installing new built-in models/runtime
  VoiceBuiltinDir := AddBackslash(AppDir) + 'voice_builtin';
  VoiceBuiltinBackupDir := VoiceBuiltinDir + '.xingyu_bak.' + Stamp;
  VoiceBuiltinTracked := False;
  VoiceBuiltinExisted := False;
  if DirExists(VoiceBuiltinDir) then
  begin
    if not RenameFile(VoiceBuiltinDir, VoiceBuiltinBackupDir) then
    begin
      if EnsureProcessesStopped(HelperTmp, AppDir, RcStop) then
        RenameFile(VoiceBuiltinDir, VoiceBuiltinBackupDir);
    end;
    if not DirExists(VoiceBuiltinBackupDir) then
    begin
      Result := '无法备份现有内置语音资源目录，请先关闭占用程序后重试。';
      ReleaseInstallLock();
      Exit;
    end;
    VoiceBuiltinExisted := True;
  end;
  VoiceBuiltinTracked := True;

  // WIN03-G / B3: Track ONLY files actually deployed by this installer package!
  // Order NewCoreDllName BEFORE .active so reverse rollback restores .active atomically FIRST!
  for I := 0 to 15 do
  begin
    CopyOnlyBackup[I] := False;
    IsVersionedCore[I] := False;
  end;
  Candidates[0] := AddBackslash(AppDir) + 'XingYuServer.exe';
  Candidates[1] := AddBackslash(AppDir) + 'XingYuTSF.dll';
  Candidates[2] := AddBackslash(AppDir) + 'x86\XingYuTSF.dll';
  Candidates[3] := AddBackslash(AppDir) + 'xingyu_ffi.dll';
  Candidates[4] := AddBackslash(AppDir) + 'xingyu-studio.exe';
  Candidates[5] := AddBackslash(AppDir) + 'xingyu_setup_helper.ps1';
  Candidates[6] := AddBackslash(AppDir) + 'xingyu.ico';
  Candidates[7] := AddBackslash(AppDir) + 'LICENSE';
  Candidates[8] := AddBackslash(AppDir) + 'PRIVACY.md';
  Candidates[9] := AddBackslash(AppDir) + 'THIRD_PARTY_NOTICES.md';
  Candidates[10] := AddBackslash(AppDir) + NewCoreDllName;
  IsVersionedCore[10] := True;
  Candidates[11] := AddBackslash(AppDir) + 'x86\' + NewCoreDllName;
  IsVersionedCore[11] := True;
  // Keep XingYuTSFCore.active continuously readable during file copy (CopyOnlyBackup) until atomic swap in ssPostInstall!
  Candidates[12] := AddBackslash(AppDir) + 'XingYuTSFCore.active';
  CopyOnlyBackup[12] := True;
  Candidates[13] := AddBackslash(AppDir) + 'x86\XingYuTSFCore.active';
  CopyOnlyBackup[13] := True;
  CandCount := 14;
  if '{#HasOptionalTwemoji}' = '1' then
  begin
    Candidates[14] := AddBackslash(AppDir) + 'assets\fonts\Twemoji.Mozilla.ttf';
    CandCount := 15;
  end;

  for I := 0 to CandCount - 1 do
  begin
    TargetPath := Candidates[I];
    if FileExists(TargetPath) then
    begin
      // WIN03-G + WIN01: Verify readability & record exact SHA-256 BEFORE and AFTER backup rename/copy!
      // Always execute BOTH file rollback AND voice_builtin rollback without boolean short-circuiting!
      if not TryComputeFileSha256(TargetPath, OrigSha) then
      begin
        RbFilesOk := RollbackTrackedBackups('', '', True, True, Dummy64, Dummy32);
        RbVoiceOk := RollbackVoiceBuiltinBackup();
        if (not RbFilesOk) or (not RbVoiceOk) then
          Result := '安装前读取现有组件校验失败：' + TargetPath + '，且部分备份回滚未完全成功，请重启后重试。'
        else
          Result := '安装前无法读取现有组件：' + TargetPath + '，已安全回滚并中止安装。';
        if (TrackedCount = 0) and (not VoiceBuiltinTracked) then
          ReleaseInstallLock();
        Exit;
      end;
      BackupPath := TargetPath + '.xingyu_bak.' + Stamp;
      if CopyOnlyBackup[I] then
        BackupOk := FileCopy(TargetPath, BackupPath, False)
      else
        BackupOk := RenameFile(TargetPath, BackupPath);
      if not BackupOk then
      begin
        if EnsureProcessesStopped(HelperTmp, AppDir, RcStop) then
        begin
          RbFilesOk := RollbackTrackedBackups('', '', True, True, Dummy64, Dummy32);
          RbVoiceOk := RollbackVoiceBuiltinBackup();
          if (not RbFilesOk) or (not RbVoiceOk) then
            Result := '无法替换正在被系统占用的组件：' + TargetPath + #13#10 +
                      '且部分备份回滚失败，请手动检查安装目录中的 .xingyu_bak.* 文件。'
          else
            Result := '无法替换正在被系统占用的组件：' + TargetPath + #13#10 +
                      '请先切换至其他输入法并关闭占用程序后重试。';
        end
        else
        begin
          InitialStopConfirmed := False;
          Result := '无法替换正在被系统占用的组件：' + TargetPath + #13#10 +
                    '且未能停止星语服务（错误码 ' + IntToStr(RcStop) + '），已保留备份文件，请重启后恢复。';
        end;
        if (TrackedCount = 0) and (not VoiceBuiltinTracked) then
          ReleaseInstallLock();
        Exit;
      end;
      // WIN03-G: Register renamed/copied backup IMMEDIATELY so post-backup hash check failures go through unified tracked rollback!
      TrackedTargets[TrackedCount] := TargetPath;
      TrackedBackups[TrackedCount] := BackupPath;
      TrackedHashes[TrackedCount] := OrigSha;
      TrackedExisted[TrackedCount] := True;
      TrackedCopyOnly[TrackedCount] := CopyOnlyBackup[I];
      TrackedVersionedCore[TrackedCount] := IsVersionedCore[I];
      TrackedRestorePendingVerify[TrackedCount] := False;
      TrackedCount := TrackedCount + 1;
      if I = 1 then
        OldDll64Hash := OrigSha
      else if I = 2 then
        OldDll32Hash := OrigSha;

      if (not TryComputeFileSha256(BackupPath, BakSha)) or (CompareText(OrigSha, BakSha) <> 0) then
      begin
        if EnsureProcessesStopped(HelperTmp, AppDir, RcStop) then
        begin
          RbFilesOk := RollbackTrackedBackups('', '', True, True, Dummy64, Dummy32);
          RbVoiceOk := RollbackVoiceBuiltinBackup();
        end
        else
        begin
          InitialStopConfirmed := False;
          RbFilesOk := False;
          RbVoiceOk := False;
        end;
        if RbFilesOk and RbVoiceOk then
          Result := '备份组件完整性校验失败：' + TargetPath + '，已完整回滚并中止安装。'
        else
          Result := '备份组件完整性校验失败：' + TargetPath + '，且部分回滚未完全成功，已保留备份以便重试恢复。';
        if (TrackedCount = 0) and (not VoiceBuiltinTracked) then
          ReleaseInstallLock();
        Exit;
      end;
      if I = 0 then
      begin
        if not EnsureProcessesStopped(HelperTmp, AppDir, RcStop) then
        begin
          InitialStopConfirmed := False;
          Result := '旧版星语服务进程未能彻底退出（错误码 ' + IntToStr(RcStop) + '），已中止覆盖安装并保留备份。请重启后重试。';
          Exit;
        end;
      end;
    end
    else
    begin
      TrackedTargets[TrackedCount] := TargetPath;
      TrackedBackups[TrackedCount] := '';
      TrackedHashes[TrackedCount] := '';
      TrackedExisted[TrackedCount] := False;
      TrackedCopyOnly[TrackedCount] := CopyOnlyBackup[I];
      TrackedVersionedCore[TrackedCount] := IsVersionedCore[I];
      TrackedRestorePendingVerify[TrackedCount] := False;
      TrackedCount := TrackedCount + 1;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  AppDir, HelperPath, Dll64, Dll32: String;
  Rc64, Rc32, RcStop, RcTask, RcRm, RcDirect: Integer;
  RecoveryClean: Boolean;
begin
  if CurStep = ssPostInstall then
  begin
    // WIN03-J3: Pre-arm non-zero failure code immediately upon entering ssPostInstall and clear to 0 ONLY
    // at final commit so any uncaught Pascal exception caught by Inno Setup STILL exits non-zero!
    InstallFailureCode := 7;
    RollbackCleanResult := False;
    AppDir := ExpandConstant('{app}');
    TrackedAppDir := AppDir;
    HelperPath := TrackedHelperTmp;
    if (HelperPath = '') or (not FileExists(HelperPath)) then
      HelperPath := AddBackslash(AppDir) + 'xingyu_setup_helper.ps1';
    Dll64 := AddBackslash(AppDir) + 'XingYuTSF.dll';
    Dll32 := AddBackslash(AppDir) + 'x86\XingYuTSF.dll';

    // WIN01-A: Acquire or renew install lock on PostInstall (covers fresh install & upgrades)
    if not AcquireOrRenewInstallLock(AppDir) then
    begin
      RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
      RollbackCleanResult := RecoveryClean;
      InstallFailureCode := 5;
      MsgBox('无法写入升级锁文件（.xingyu_install.lock），已中止后续提交（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请以管理员权限重试。', mbCriticalError, MB_OK);
      Exit;
    end;

    // Verify both versioned hot-swap Core DLLs were deployed and atomically publish XingYuTSFCore.active pointers
    if (NewCoreDllName = '') or
       (not FileExists(AddBackslash(AppDir) + NewCoreDllName)) or
       (IsWin64 and (not FileExists(AddBackslash(AppDir) + 'x86\' + NewCoreDllName))) or
       (not WriteCoreActivePointerAtomic(AddBackslash(AppDir) + 'XingYuTSFCore.active', NewCoreDllName)) or
       (IsWin64 and (not WriteCoreActivePointerAtomic(AddBackslash(AppDir) + 'x86\XingYuTSFCore.active', NewCoreDllName))) then
    begin
      RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
      RollbackCleanResult := RecoveryClean;
      if RecoveryClean then ReleaseInstallLock();
      MsgBox('写入版本化 TSF 核心模块或激活指针（XingYuTSFCore.active）失败，已中止提交并执行回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请检查磁盘权限后重试。', mbCriticalError, MB_OK);
      InstallFailureCode := 8;
      Exit;
    end;

    // WIN02 + WIN03-F: Record registration attempt BEFORE invoking regsvr32 so partial failed registration is cleaned on rollback!
    AttemptedRegX64 := True;
    Rc64 := RunRegSvr32(ExpandConstant('{sys}'), Dll64, False);
    RegisteredNewX64 := (Rc64 = 0);
    Rc32 := 0;
    if IsWin64 then
    begin
      AttemptedRegX86 := True;
      Rc32 := RunRegSvr32(ExpandConstant('{syswow64}'), Dll32, False);
      RegisteredNewX86 := (Rc32 = 0);
    end;

    if (Rc64 <> 0) or (Rc32 <> 0) then
    begin
      RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
      RollbackCleanResult := RecoveryClean;
      if RecoveryClean then
        ReleaseInstallLock();
      if RecoveryClean then
        MsgBox(
          '注册 Windows TSF 输入法组件失败（x64=' + IntToStr(Rc64) + ', x86=' + IntToStr(Rc32) +
          '），已完整回滚并恢复安装前状态。请确保以管理员权限运行安装程序。',
          mbCriticalError, MB_OK)
      else
        MsgBox(
          '注册 Windows TSF 输入法组件失败（x64=' + IntToStr(Rc64) + ', x86=' + IntToStr(Rc32) +
          '），且自动回滚或原组件重新注册未完全成功。请重启后重新运行安装程序恢复。',
          mbCriticalError, MB_OK);
      InstallFailureCode := 1;
      Exit;
    end;

    // WIN02-C / WIN04: Confirm zero stale/respawned servers remain BEFORE starting the new elevated Server!
    // Old server was already cleanly flushed in PrepareToInstall; ForceUnreachable cleans any accidental uninitialized respawn.
    if not EnsureProcessesStoppedEx(HelperPath, AppDir, True, RcStop) then
    begin
      RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
      RollbackCleanResult := RecoveryClean;
      if RecoveryClean then ReleaseInstallLock();
      MsgBox(
        '启动新版候选服务前未能停止残留旧服务进程（错误码 ' + IntToStr(RcStop) +
        '），已中止提交并执行回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请重启后重试安装。',
        mbCriticalError, MB_OK);
      InstallFailureCode := 3;
      Exit;
    end;

    // WIN03-E: Never re-snapshot AFTER old server was already stopped! If the original pre-upgrade snapshot
    // is missing, abort commit and roll back cleanly rather than overwriting the prior running state!
    if (not TaskBackedUp) or (TaskBackupFile = '') or (not FileExists(TaskBackupFile)) then
    begin
      RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
      RollbackCleanResult := RecoveryClean;
      if RecoveryClean then ReleaseInstallLock();
      MsgBox(
        '安装前采集的计划任务与运行状态原始快照已丢失，为防止破坏可逆性已中止提交并执行回滚（完整回滚=' +
        IntToStr(Ord(RecoveryClean)) + '）。请重新运行安装程序。',
        mbCriticalError, MB_OK);
      InstallFailureCode := 6;
      Exit;
    end;

    // WIN03-D/E / WIN02-C / WIN04: Configure or cleanly remove elevated task, and STRICTLY verify final server launch!
    if WizardIsTaskSelected('autostart') then
    begin
      TaskModified := True;
      StartedNewServer := True;
      if not AcquireOrRenewInstallLockEx(AppDir, True) then
      begin
        RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
        RollbackCleanResult := RecoveryClean;
        if RecoveryClean then ReleaseInstallLock();
        MsgBox('无法更新升级锁状态，已中止提交并执行回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。', mbCriticalError, MB_OK);
        InstallFailureCode := 5;
        Exit;
      end;
      RcTask := RunHelperScript(HelperPath, 'SetupTask', AppDir);
      if RcTask <> 0 then
      begin
        // WIN02-C: Re-verify zero residual half-started processes BEFORE trying direct fallback launch!
        if not EnsureProcessesStoppedEx(HelperPath, AppDir, True, RcStop) then
        begin
          RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
          RollbackCleanResult := RecoveryClean;
          if RecoveryClean then ReleaseInstallLock();
          MsgBox(
            '计划任务启动验证失败（' + IntToStr(RcTask) + '），且清理残留服务失败（' + IntToStr(RcStop) +
            '），已中止提交并执行回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请重启后重试。',
            mbCriticalError, MB_OK);
          InstallFailureCode := 4;
          Exit;
        end;
        if not AcquireOrRenewInstallLockEx(AppDir, True) then
        begin
          RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
          RollbackCleanResult := RecoveryClean;
          if RecoveryClean then ReleaseInstallLock();
          MsgBox('无法更新升级锁状态，已中止直接启动并执行回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。', mbCriticalError, MB_OK);
          InstallFailureCode := 5;
          Exit;
        end;
        RcDirect := RunHelperScript(HelperPath, 'StartServerDirect', AppDir);
        if RcDirect <> 0 then
        begin
          RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
          RollbackCleanResult := RecoveryClean;
          if RecoveryClean then ReleaseInstallLock();
          MsgBox(
            '高权限候选服务启动及直接拉起验证均未通过（计划任务=' + IntToStr(RcTask) +
            ', 直接启动=' + IntToStr(RcDirect) +
            '），已中止提交并回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请检查安全软件拦截后重试。',
            mbCriticalError, MB_OK);
          InstallFailureCode := 4;
          Exit;
        end;
        if (RcTask = 21) or (RcTask = 22) then
          MsgBox(
            '输入法组件与开机计划任务 XingYuIME_Server 已注册，且已通过直接启动成功运行高权限候选服务（计划任务首次拉起校验未即时就绪，错误码 ' + IntToStr(RcTask) +
            '）。',
            mbInformation, MB_OK)
        else if RcTask = 20 then
          MsgBox(
            '输入法组件已注册并成功启动高权限候选服务，但注册开机计划任务失败（错误码 20），下次开机可能需手动启动或重新运行安装程序。',
            mbInformation, MB_OK)
        else
          MsgBox(
            '输入法组件已注册并成功直接启动高权限候选服务，但开机计划任务状态未确认（错误码 ' + IntToStr(RcTask) +
            '），建议检查任务计划程序或稍后重新运行安装程序。',
            mbInformation, MB_OK);
      end;
    end
    else
    begin
      TaskModified := True;
      RcRm := RunHelperScript(HelperPath, 'RemoveTask', '');
      if RcRm <> 0 then
      begin
        RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
        RollbackCleanResult := RecoveryClean;
        if RecoveryClean then ReleaseInstallLock();
        if RecoveryClean then
          MsgBox(
            '已取消勾选开机高权限守护，但清理旧版计划任务 XingYuIME_Server 失败（错误码 ' + IntToStr(RcRm) +
            '），已完整回滚并恢复原版本与原计划任务。请先检查任务计划程序后重试。',
            mbCriticalError, MB_OK)
        else
          MsgBox(
            '已取消勾选开机高权限守护，清理旧版计划任务 XingYuIME_Server 失败（错误码 ' + IntToStr(RcRm) +
            '），且自动回滚未完全成功。请重启后手动清理任务并重装恢复。',
            mbCriticalError, MB_OK);
        InstallFailureCode := 2;
        Exit;
      end;
      // WIN02-C: Re-verify zero processes before direct launch!
      if not EnsureProcessesStoppedEx(HelperPath, AppDir, True, RcStop) then
      begin
        RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
        RollbackCleanResult := RecoveryClean;
        if RecoveryClean then ReleaseInstallLock();
        MsgBox(
          '直接启动候选服务前未能确保旧进程退出（错误码 ' + IntToStr(RcStop) +
          '），已中止提交并回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请重启后重试。',
          mbCriticalError, MB_OK);
        InstallFailureCode := 4;
        Exit;
      end;
      StartedNewServer := True;
      if not AcquireOrRenewInstallLockEx(AppDir, True) then
      begin
        RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
        RollbackCleanResult := RecoveryClean;
        if RecoveryClean then ReleaseInstallLock();
        MsgBox('无法更新升级锁状态，已中止直接启动并执行回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。', mbCriticalError, MB_OK);
        InstallFailureCode := 5;
        Exit;
      end;
      RcDirect := RunHelperScript(HelperPath, 'StartServerDirect', AppDir);
      if RcDirect <> 0 then
      begin
        RecoveryClean := RollbackInstallationState(HelperPath, AppDir);
        RollbackCleanResult := RecoveryClean;
        if RecoveryClean then ReleaseInstallLock();
        MsgBox(
          '启动星语候选服务或会话管道就绪验证失败（错误码 ' + IntToStr(RcDirect) +
          '），已中止提交并回滚（完整回滚=' + IntToStr(Ord(RecoveryClean)) + '）。请检查安全软件拦截后重试。',
          mbCriticalError, MB_OK);
        InstallFailureCode := 4;
        Exit;
      end;
    end;

    ReleaseInstallLock();
    InstallFailureCode := 0;
    InstallCommitted := True;
    CleanupTrackedBackups();
    CleanupStaleCoreDllsInDir(AppDir, NewCoreDllName);
    if IsWin64 then
      CleanupStaleCoreDllsInDir(AddBackslash(AppDir) + 'x86', NewCoreDllName);
  end;
end;

// WIN03-J1/J2/J3: Never show Inno Setup's misleading default "Completed" text when ssPostInstall rolled back;
// dynamically re-adjust label heights/positions so longer messages are never clipped, and report exact rollback scope!
procedure CurPageChanged(CurPageID: Integer);
var
  DeltaY: Integer;
begin
  if (CurPageID = wpFinished) and ((InstallFailureCode <> 0) or (not InstallCommitted)) then
  begin
    if RollbackCleanResult then
    begin
      WizardForm.FinishedHeadingLabel.Caption := '星语输入法安装未完成（核心组件已回滚）';
      WizardForm.FinishedLabel.Caption :=
        '安装提交阶段发生错误（错误码 ' + IntToStr(InstallFailureCode) + '），安装程序已自动回滚核心程序文件、TSF 注册与计划任务，您的个人词库与设置未受影响。' + #13#10 + #13#10 +
        '注意：若安装阶段已更新卸载记录或快捷方式，重新成功运行安装程序后将自动覆盖修复。点击“完成”退出向导。';
    end
    else
    begin
      WizardForm.FinishedHeadingLabel.Caption := '星语输入法安装未完成（回滚未完全成功）';
      WizardForm.FinishedLabel.Caption :=
        '安装提交阶段发生错误（错误码 ' + IntToStr(InstallFailureCode) + '），且自动回滚未能完全恢复所有组件。' + #13#10 + #13#10 +
        '请重启电脑后重新运行安装程序进行修复，点击“完成”退出向导。';
    end;
    DeltaY := WizardForm.AdjustLabelHeight(WizardForm.FinishedHeadingLabel);
    WizardForm.FinishedLabel.Top := WizardForm.FinishedLabel.Top + DeltaY;
    DeltaY := WizardForm.AdjustLabelHeight(WizardForm.FinishedLabel);
    if WizardForm.RunList.Visible then
      WizardForm.RunList.Top := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height + ScaleY(12);
  end;
end;

procedure DeinitializeSetup();
var
  HelperToUse: String;
begin
  // WIN01-B / WIN02-B / WIN03-D/E/F/G/H: Run unified idempotent rollback for ANY uncommitted install
  // (fresh OR upgrade!) before releasing the install lock!
  if (not InstallCommitted) and
     ((TrackedCount > 0) or VoiceBuiltinTracked or AttemptedRegX64 or AttemptedRegX86 or RegisteredNewX64 or RegisteredNewX86 or UnregisteredOldX64 or UnregisteredOldX86 or TaskModified or StartedNewServer or PrevServerNeedsRestart) then
  begin
    HelperToUse := TrackedHelperTmp;
    if ((HelperToUse = '') or (not FileExists(HelperToUse))) and (TrackedAppDir <> '') then
      HelperToUse := AddBackslash(TrackedAppDir) + 'xingyu_setup_helper.ps1';
    if not RollbackInstallationState(HelperToUse, TrackedAppDir) then
      Log('Warning: DeinitializeSetup rollback reported incomplete recovery; keeping remaining backups safely.');
  end;
  ReleaseInstallLock();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  AppDir, HelperPath: String;
  RcStop, Rc64, Rc32, RcRm: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    AppDir := ExpandConstant('{app}');
    HelperPath := AddBackslash(AppDir) + 'xingyu_setup_helper.ps1';

    // WIN03-I: Hold .xingyu_install.lock during uninstall so TSF cannot respawn XingYuServer mid-uninstall,
    // and check StopProcesses exit code (aborting if running processes cannot be cleanly stopped)!
    if not AcquireOrRenewInstallLock(AppDir) then
    begin
      MsgBox(
        '卸载阶段无法创建锁文件（.xingyu_install.lock），已中止卸载以防组件处于半卸载状态。请以管理员权限重试。',
        mbCriticalError, MB_OK);
      Abort();
    end;

    // WIN03-I: Abort uninstall if helper script is missing (never silently skip StopProcesses / RemoveTask)!
    if not FileExists(HelperPath) then
    begin
      ReleaseInstallLock();
      MsgBox(
        '卸载所需的辅助脚本（xingyu_setup_helper.ps1）缺失，无法安全停止星语服务或移除计划任务，已中止卸载以防组件或高权限任务残留。请重新运行安装程序修复后再卸载。',
        mbCriticalError, MB_OK);
      Abort();
    end;

    RcStop := RunHelperScript(HelperPath, 'StopProcesses', AppDir);
    if RcStop <> 0 then
    begin
      ReleaseInstallLock();
      MsgBox(
        '卸载过程中未能停止星语服务或设置中心进程（错误码 ' + IntToStr(RcStop) +
        '），已中止卸载以防组件残留或损坏。请先关闭星语设置中心并切换至其他输入法后重试。',
        mbCriticalError, MB_OK);
      Abort();
    end;
    RcRm := RunHelperScript(HelperPath, 'RemoveTask', '');
    if RcRm <> 0 then
    begin
      ReleaseInstallLock();
      MsgBox(
        '卸载过程中移除计划任务 XingYuIME_Server 失败（错误码 ' + IntToStr(RcRm) +
        '），已中止卸载以防残留高权限任务。请以管理员权限重试。',
        mbCriticalError, MB_OK);
      Abort();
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

procedure DeinitializeUninstall();
begin
  ReleaseInstallLock();
end;
