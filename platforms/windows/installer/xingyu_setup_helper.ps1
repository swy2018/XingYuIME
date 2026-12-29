param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('StopProcesses', 'StopProcessesForce', 'SetupTask', 'RemoveTask', 'StartServerDirect', 'BackupTask', 'RestoreTask', 'RestartRestoredServer')]
    [string]$Action,

    [string]$AppDir = '',
    [string]$TaskBackupPath = ''
)

$ErrorActionPreference = 'Stop'

# WIN02-A / WIN03-A/B/C: Direct Win32 process image path, token elevation, session pipe PID, and timed IPC v2 Ping
# (eliminates unbounded synchronous CIM queries and verifies exact session pipe ownership!)
if (-not ('XingYuSetupNative' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;

public static class XingYuSetupNative {
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool QueryFullProcessImageNameW(IntPtr proc, uint flags, StringBuilder buf, ref uint size);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool ProcessIdToSessionId(uint pid, out uint sessionId);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetNamedPipeServerProcessId(IntPtr pipe, out uint serverPid);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr proc, uint access, out IntPtr token);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool GetTokenInformation(IntPtr token, int cls, out int val, int sz, out int ret);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CloseHandle(IntPtr h);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateProcess(IntPtr proc, uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint WaitForSingleObject(IntPtr h, uint ms);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetProcessTimes(IntPtr proc, out long ct, out long ex, out long kr, out long us);

    const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
    const uint PROCESS_TERMINATE = 0x0001;
    const uint SYNCHRONIZE = 0x00100000;
    const uint WAIT_OBJECT_0 = 0;

    static bool IsHandleSignaledExited(IntPtr h, uint waitMs) {
        return WaitForSingleObject(h, waitMs) == WAIT_OBJECT_0;
    }

    const uint RESP_FLAG_CAP_GRACEFUL_FLUSH = (1u << 12);

    // WIN03-J4: Single monotonic Stopwatch budget shared across Connect + WriteAsync + ReadAsync (never 3x timeoutMs!)
    // Returns: 1 = v2 Handled, 0 = v2 Rejected/Failed (rHandled == 0), -1 = Unreachable / PID mismatch / non-v2
    static int SendPipeMsgToPid(uint targetPid, uint msgType, int timeoutMs, out uint respFlags) {
        respFlags = 0;
        if (timeoutMs <= 0) return -1;
        uint targetSid = 0;
        if (!ProcessIdToSessionId(targetPid, out targetSid)) {
            return -1;
        }
        string pipeName = "XingYuIME_v1_S" + targetSid.ToString();
        var sw = System.Diagnostics.Stopwatch.StartNew();
        try {
            using (var client = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous)) {
                int rem = timeoutMs - (int)sw.ElapsedMilliseconds;
                if (rem <= 0) return -1;
                client.Connect(rem);
                uint serverPid = 0;
                if (!GetNamedPipeServerProcessId(client.SafePipeHandle.DangerousGetHandle(), out serverPid) || serverPid != targetPid) {
                    return -1;
                }
                rem = timeoutMs - (int)sw.ElapsedMilliseconds;
                if (rem <= 0) return -1;
                byte[] req = new byte[32];
                BitConverter.GetBytes((uint)2).CopyTo(req, 0);
                BitConverter.GetBytes(msgType).CopyTo(req, 4);
                var wTask = client.WriteAsync(req, 0, 32);
                if (!wTask.Wait(rem)) return -1;
                byte[] resp = new byte[32];
                int got = 0;
                while (got < 32) {
                    rem = timeoutMs - (int)sw.ElapsedMilliseconds;
                    if (rem <= 0) return -1;
                    var rTask = client.ReadAsync(resp, got, 32 - got);
                    if (!rTask.Wait(rem)) return -1;
                    int n = rTask.Result;
                    if (n <= 0) return -1;
                    got += n;
                }
                if (BitConverter.ToUInt32(resp, 0) != 2) return -1;
                respFlags = BitConverter.ToUInt32(resp, 12);
                return BitConverter.ToUInt32(resp, 4) == 1 ? 1 : 0;
            }
        } catch {
            return -1;
        }
    }

    static bool IsLegacyPre11Binary(string exePath) {
        try {
            var vi = System.Diagnostics.FileVersionInfo.GetVersionInfo(exePath);
            if (vi.FileMajorPart == 0 && vi.FileMinorPart == 0 && vi.FileBuildPart == 0) {
                // WIN02-E: Missing VERSIONINFO (0.0.0) is UNKNOWN — never blindly allow forced kill on Ping failure!
                // Responsive pre-1.1 servers still upgrade cleanly via Ping(8) succeeding without CapGracefulFlush.
                return false;
            }
            return (vi.FileMajorPart < 1) || (vi.FileMajorPart == 1 && vi.FileMinorPart < 1);
        } catch {
            return false;
        }
    }

    static int RemainingBudgetMs(System.Diagnostics.Stopwatch sw, int totalBudgetMs) {
        long rem = (long)totalBudgetMs - sw.ElapsedMilliseconds;
        return rem > 0 ? (int)Math.Min(rem, int.MaxValue) : 0;
    }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool WaitNamedPipeW(string name, uint timeoutMs);

    static bool SessionPipeExistsForPid(uint targetPid) {
        uint targetSid = 0;
        // A5: Fail CLOSED (return true) when session ID cannot be verified!
        if (!ProcessIdToSessionId(targetPid, out targetSid)) return true;
        string fullName = @"\\.\pipe\XingYuIME_v1_S" + targetSid.ToString();
        if (WaitNamedPipeW(fullName, 1)) return true;
        int err = Marshal.GetLastWin32Error();
        // ERROR_FILE_NOT_FOUND (2) => pipe does not exist at all; ERROR_SEM_TIMEOUT (121) / access errors => assume exists
        return err != 2;
    }

    // WIN02-E + WIN03-J4/J5 + WIN04: Single monotonic Stopwatch governs ALL waits (Ping + GracefulShutdown + exit wait).
    // When allowForceOnUnreachablePipe is true (post-copy ssPostInstall / rollback) OR when no session named pipe even
    // exists after the wait budget (uninitialized cold respawn that never processed keystrokes), allow clean termination
    // instead of aborting install/rollback!
    static bool TryGracefulFlushAndExitServer(
        uint targetPid,
        IntPtr procHandle,
        string exePath,
        long creationFileTimeUtc,
        bool allowForceOnUnreachablePipe,
        System.Diagnostics.Stopwatch globalSw,
        int globalBudgetMs,
        out string fatalErr
    ) {
        fatalErr = null;
        bool isLegacy = IsLegacyPre11Binary(exePath);
        double ageSec = (DateTime.UtcNow.ToFileTimeUtc() - creationFileTimeUtc) / 10000000.0;
        int desiredBudgetMs = allowForceOnUnreachablePipe
            ? 2000
            : ((!isLegacy && ageSec >= -5.0 && ageSec < 35.0) ? 15000 : 2000);
        // Reserve 3500ms of global budget for GracefulShutdown(19) + post-shutdown exit wait when possible.
        int globalAvailForPing = Math.Max(0, RemainingBudgetMs(globalSw, globalBudgetMs) - 3500);
        int pingBudgetMs = Math.Max(0, Math.Min(desiredBudgetMs, globalAvailForPing));
        var sw = System.Diagnostics.Stopwatch.StartNew();
        uint pingFlags = 0;
        int pingRc = -1;
        while (pingBudgetMs > 0) {
            int remLocal = pingBudgetMs - (int)sw.ElapsedMilliseconds;
            int remGlobal = Math.Max(0, RemainingBudgetMs(globalSw, globalBudgetMs) - 3500);
            int remMs = Math.Min(remLocal, remGlobal);
            if (remMs <= 0) break;
            int perTryMs = Math.Min(800, remMs);
            pingRc = SendPipeMsgToPid(targetPid, 8, perTryMs, out pingFlags);
            if (pingRc == 1) {
                break;
            }
            int waitExitMs = Math.Min(150, Math.Min(Math.Max(0, pingBudgetMs - (int)sw.ElapsedMilliseconds), RemainingBudgetMs(globalSw, globalBudgetMs)));
            if (IsHandleSignaledExited(procHandle, (uint)waitExitMs)) {
                return true;
            }
            if ((int)sw.ElapsedMilliseconds >= pingBudgetMs) {
                break;
            }
        }
        if (pingRc != 1) {
            int finalCheckMs = Math.Min(200, RemainingBudgetMs(globalSw, globalBudgetMs));
            if (IsHandleSignaledExited(procHandle, (uint)finalCheckMs)) {
                return true;
            }
            // A5: Allow clean termination when:
            // 1. Confirmed pre-1.1 legacy binary, OR
            // 2. Post-copy / rollback force cleanup (only when InitialStopConfirmed already flushed pre-upgrade server), OR
            // 3. Young cold-starting respawn (<35s old) that never opened a session pipe even after >=1 Ping attempt!
            bool uninitializedColdRespawn = (pingBudgetMs > 0) && (ageSec >= -5.0 && ageSec < 35.0)
                && (pingRc == -1) && !SessionPipeExistsForPid(targetPid);
            if (isLegacy || allowForceOnUnreachablePipe || uninitializedColdRespawn) {
                return false;
            }
            fatalErr = "XingYuServer PID=" + targetPid + " failed IPC v2 Ping handshake (rc=" + pingRc + ", budgetMs=" + pingBudgetMs + "); aborting forced termination to avoid losing unflushed word frequencies";
            return false;
        }
        bool supportsGracefulFlush = (pingFlags & RESP_FLAG_CAP_GRACEFUL_FLUSH) != 0;
        if (!supportsGracefulFlush) {
            // Confirmed valid IPC v2 Ping without CapGracefulFlush -> legacy v1.0.x server.
            int legacyFlushMs = Math.Min(800, RemainingBudgetMs(globalSw, globalBudgetMs));
            if (legacyFlushMs > 0) {
                uint dummyFlags = 0;
                SendPipeMsgToPid(targetPid, 18, legacyFlushMs, out dummyFlags);
            }
            return false;
        }
        int shutTimeoutMs = Math.Min(3000, RemainingBudgetMs(globalSw, globalBudgetMs));
        if (shutTimeoutMs <= 0) {
            if (IsHandleSignaledExited(procHandle, 0)) {
                return true;
            }
            fatalErr = "Global stop budget exhausted before GracefulShutdown(19) for XingYuServer PID=" + targetPid;
            return false;
        }
        uint shutFlags = 0;
        int shutRc = SendPipeMsgToPid(targetPid, 19, shutTimeoutMs, out shutFlags);
        if (shutRc == 1) {
            return true; // Atomic shutdown freeze + disk flush + WM_CLOSE confirmed!
        }
        int postShutWaitMs = Math.Min(300, RemainingBudgetMs(globalSw, globalBudgetMs));
        if (IsHandleSignaledExited(procHandle, (uint)postShutWaitMs)) {
            return true;
        }
        fatalErr = "XingYuServer PID=" + targetPid + " advertised CapGracefulFlush but GracefulShutdown(19) failed/timed out (rc=" + shutRc + "); aborting stop to preserve learned word frequencies";
        return false;
    }

    public static bool IsAppServerRunningInCurrentSession(string normAppDir) {
        string serverPrefix = Path.GetFullPath(Path.Combine(normAppDir, "XingYuServer.exe")).ToLowerInvariant();
        uint curSid = GetCurrentSessionId();
        var all = System.Diagnostics.Process.GetProcesses();
        foreach (var proc in all) {
            uint pid = 0;
            string pname = null;
            try {
                pid = (uint)proc.Id;
                pname = proc.ProcessName;
            } catch {
                continue;
            } finally {
                proc.Dispose();
            }
            if (string.IsNullOrEmpty(pname) || !pname.StartsWith("XingYuServer", StringComparison.OrdinalIgnoreCase)) continue;
            uint psid = 0;
            if (!ProcessIdToSessionId(pid, out psid) || psid != curSid) continue;
            IntPtr h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, false, pid);
            if (h == IntPtr.Zero) continue;
            try {
                if (IsHandleSignaledExited(h, 0)) continue;
                string exePath = QueryPathFromHandle(h);
                if (string.IsNullOrEmpty(exePath)) continue;
                string exeFull = Path.GetFullPath(exePath).ToLowerInvariant();
                if (exeFull == serverPrefix || exeFull.StartsWith(serverPrefix + ".xingyu_bak.")) {
                    return true;
                }
            } finally {
                CloseHandle(h);
            }
        }
        return false;
    }

    static string QueryPathFromHandle(IntPtr h) {
        var sb = new StringBuilder(1024);
        uint sz = (uint)sb.Capacity;
        if (QueryFullProcessImageNameW(h, 0, sb, ref sz)) {
            return sb.ToString(0, (int)sz);
        }
        return null;
    }

    public static string GetImagePath(uint pid) {
        IntPtr p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if (p == IntPtr.Zero) return null;
        try {
            return QueryPathFromHandle(p);
        } finally {
            CloseHandle(p);
        }
    }

    // WIN02-A: Single-handle identity verification + termination + exit wait (zero PID-reuse race, zero blind kills!).
    // Returns empty string on clean success (zero matching or unverifiable product processes alive), or exact error detail.
    public static string StopAndVerifyAppProcesses(string normAppDir, bool allowForceOnUnreachablePipe) {
        string serverPrefix = Path.GetFullPath(Path.Combine(normAppDir, "XingYuServer.exe")).ToLowerInvariant();
        string studioExact = Path.GetFullPath(Path.Combine(normAppDir, "xingyu-studio.exe")).ToLowerInvariant();

        var tracked = new System.Collections.Generic.Dictionary<string, IntPtr>();
        var gracefulTried = new System.Collections.Generic.HashSet<string>();
        // WIN03-J5: Single 32s monotonic total budget governing ALL waits (Ping + GracefulShutdown + exit waits)
        // across every session/process so StopProcesses ALWAYS finishes cleanly inside the outer 45s helper timeout!
        var globalStopSw = System.Diagnostics.Stopwatch.StartNew();
        const int globalStopBudgetMs = 32000;
        try {
            for (int round = 0; round < 3; round++) {
                var all = System.Diagnostics.Process.GetProcesses();
                foreach (var proc in all) {
                    uint pid = 0;
                    string pname = null;
                    try {
                        pid = (uint)proc.Id;
                        pname = proc.ProcessName;
                    } catch {
                        continue;
                    } finally {
                        proc.Dispose();
                    }
                    if (string.IsNullOrEmpty(pname)) continue;
                    bool nameMatch = pname.StartsWith("XingYuServer", StringComparison.OrdinalIgnoreCase)
                        || pname.Equals("xingyu-studio", StringComparison.OrdinalIgnoreCase);
                    if (!nameMatch) continue;

                    // Open ONE handle with query + terminate + wait rights so identity & termination bind to the exact same process!
                    IntPtr h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE, false, pid);
                    if (h == IntPtr.Zero) {
                        int err = Marshal.GetLastWin32Error();
                        if (err == 87) continue; // ERROR_INVALID_PARAMETER -> already exited
                        // WIN02-D: Even on fallback query handle, require SYNCHRONIZE + WAIT_OBJECT_0 before treating as exited!
                        IntPtr hq = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, false, pid);
                        if (hq != IntPtr.Zero) {
                            try {
                                if (IsHandleSignaledExited(hq, 0)) continue;
                            } finally {
                                CloseHandle(hq);
                            }
                        }
                        return "Cannot open matching process PID=" + pid + " (" + pname + ", Win32=" + err + ") for verification/termination";
                    }

                    bool keepHandle = false;
                    try {
                        if (IsHandleSignaledExited(h, 0)) {
                            continue;
                        }
                        string exePath = QueryPathFromHandle(h);
                        if (string.IsNullOrEmpty(exePath)) {
                            if (IsHandleSignaledExited(h, 0)) continue;
                            return "Cannot verify executable image path for active matching process PID=" + pid + " (" + pname + ")";
                        }
                        string exeFull = Path.GetFullPath(exePath).ToLowerInvariant();
                        bool isServer = (exeFull == serverPrefix) || exeFull.StartsWith(serverPrefix + ".xingyu_bak.");
                        bool isStudio = (exeFull == studioExact);
                        if (!isServer && !isStudio) {
                            continue;
                        }
                        long ct = 0, ex = 0, kr = 0, us = 0;
                        if (!GetProcessTimes(h, out ct, out ex, out kr, out us)) {
                            if (IsHandleSignaledExited(h, 0)) continue;
                            return "Cannot read creation time for matched process PID=" + pid;
                        }
                        string key = pid.ToString() + ":" + ct.ToString();
                        if (round < 2) {
                            // WIN02-E + WIN03-J5: Track first graceful flush/exit attempt per (PID, creationTime) with shared global budget!
                            if (isServer && gracefulTried.Add(key)) {
                                string fatalFlushErr;
                                TryGracefulFlushAndExitServer(pid, h, exePath, ct, allowForceOnUnreachablePipe, globalStopSw, globalStopBudgetMs, out fatalFlushErr);
                                if (!string.IsNullOrEmpty(fatalFlushErr)) {
                                    return fatalFlushErr;
                                }
                                int graceExitWaitMs = Math.Min(2000, RemainingBudgetMs(globalStopSw, globalStopBudgetMs));
                                if (IsHandleSignaledExited(h, (uint)graceExitWaitMs)) {
                                    if (!tracked.ContainsKey(key)) {
                                        tracked[key] = h;
                                        keepHandle = true;
                                    }
                                    continue;
                                }
                            }
                            if (RemainingBudgetMs(globalStopSw, globalStopBudgetMs) <= 0) {
                                return "Global stop budget (32s) exhausted before confirming termination of PID=" + pid;
                            }
                            TerminateProcess(h, 1);
                            int termWaitMs = Math.Min(2500, RemainingBudgetMs(globalStopSw, globalStopBudgetMs));
                            WaitForSingleObject(h, (uint)termWaitMs);
                        }
                        if (!tracked.ContainsKey(key)) {
                            tracked[key] = h;
                            keepHandle = true;
                        }
                    } finally {
                        if (!keepHandle) CloseHandle(h);
                    }
                }

                // WIN02-D + WIN03-J5: Require WaitForSingleObject(handle, ...) == WAIT_OBJECT_0 on the exact same handle,
                // bounded by globalStopBudgetMs so multi-process stops never overrun the outer 45s helper ceiling!
                bool anyAlive = false;
                foreach (var kv in tracked) {
                    if (!IsHandleSignaledExited(kv.Value, 0)) {
                        if (round < 2 && RemainingBudgetMs(globalStopSw, globalStopBudgetMs) > 0) {
                            TerminateProcess(kv.Value, 1);
                            int survWaitMs = Math.Min(1500, RemainingBudgetMs(globalStopSw, globalStopBudgetMs));
                            if (!IsHandleSignaledExited(kv.Value, (uint)survWaitMs)) {
                                anyAlive = true;
                            }
                        } else {
                            anyAlive = true;
                        }
                    }
                }
                if (round >= 1 && !anyAlive && round == 2) {
                    return "";
                }
            }

            var survivors = new System.Collections.Generic.List<string>();
            foreach (var kv in tracked) {
                if (!IsHandleSignaledExited(kv.Value, 0)) {
                    survivors.Add(kv.Key);
                }
            }
            if (survivors.Count > 0) {
                return "Process(es) could not be confirmed exited (WAIT_OBJECT_0 not signaled): " + string.Join(", ", survivors.ToArray());
            }
            return "";
        } finally {
            foreach (var kv in tracked) {
                CloseHandle(kv.Value);
            }
        }
    }

    public static uint GetCurrentSessionId() {
        uint sid = 0;
        ProcessIdToSessionId((uint)System.Diagnostics.Process.GetCurrentProcess().Id, out sid);
        return sid;
    }

    public static bool IsElevated(uint pid) {
        IntPtr p = OpenProcess(0x1000, false, pid);
        if (p == IntPtr.Zero) return false;
        IntPtr t = IntPtr.Zero;
        try {
            if (!OpenProcessToken(p, 0x0008, out t)) return false;
            int elev = 0, ret = 0;
            return GetTokenInformation(t, 20, out elev, 4, out ret) && elev != 0;
        } finally {
            if (t != IntPtr.Zero) CloseHandle(t);
            CloseHandle(p);
        }
    }

    // WIN03-A/B + WIN03-J4: Connect strictly to current session's pipe, verify server PID + exact executable path +
    // optional elevated token, and execute a real timed IPC v2 Ping (MsgType=8) sharing ONE monotonic timeoutMs budget!
    public static bool VerifySessionPipeAndPing(string expectedExeLower, bool requireElevated, int timeoutMs) {
        if (timeoutMs <= 0) return false;
        uint sid = GetCurrentSessionId();
        string pipeName = "XingYuIME_v1_S" + sid.ToString();
        var sw = System.Diagnostics.Stopwatch.StartNew();
        try {
            using (var client = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous)) {
                int rem = timeoutMs - (int)sw.ElapsedMilliseconds;
                if (rem <= 0) return false;
                client.Connect(rem);
                uint serverPid = 0;
                if (!GetNamedPipeServerProcessId(client.SafePipeHandle.DangerousGetHandle(), out serverPid) || serverPid == 0) {
                    return false;
                }
                string srvPath = GetImagePath(serverPid);
                if (string.IsNullOrEmpty(srvPath)) return false;
                string normSrv = Path.GetFullPath(srvPath).ToLowerInvariant();
                if (normSrv != expectedExeLower) return false;
                if (requireElevated && !IsElevated(serverPid)) return false;

                rem = timeoutMs - (int)sw.ElapsedMilliseconds;
                if (rem <= 0) return false;
                byte[] req = new byte[32];
                // version = 2, type = 8 (Ping)
                BitConverter.GetBytes((uint)2).CopyTo(req, 0);
                BitConverter.GetBytes((uint)8).CopyTo(req, 4);
                var wTask = client.WriteAsync(req, 0, 32);
                if (!wTask.Wait(rem)) return false;
                byte[] resp = new byte[32];
                int got = 0;
                while (got < 32) {
                    rem = timeoutMs - (int)sw.ElapsedMilliseconds;
                    if (rem <= 0) return false;
                    var rTask = client.ReadAsync(resp, got, 32 - got);
                    if (!rTask.Wait(rem)) return false;
                    int n = rTask.Result;
                    if (n <= 0) return false;
                    got += n;
                }
                uint rVer = BitConverter.ToUInt32(resp, 0);
                uint rHandled = BitConverter.ToUInt32(resp, 4);
                return rVer == 2 && rHandled == 1;
            }
        } catch {
            return false;
        }
    }
}
"@
}

function Get-NormalizedDir([string]$Dir) {
    if ([string]::IsNullOrWhiteSpace($Dir)) { return '' }
    return [System.IO.Path]::GetFullPath($Dir).TrimEnd('\').ToLowerInvariant()
}

function Wait-ServerPipeReady([string]$ServerExe, [bool]$RequireElevated) {
    $normExe = ([System.IO.Path]::GetFullPath($ServerExe)).ToLowerInvariant()
    # WIN03-J4: Monotonic 20s Stopwatch budget accommodates cold startup with large extra dicts + Rime models.
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $budgetMs = 20000
    while ($sw.ElapsedMilliseconds -lt $budgetMs) {
        $remTotal = $budgetMs - [int]$sw.ElapsedMilliseconds
        if ($remTotal -le 0) { break }
        $remMs = [int][Math]::Min(800, $remTotal)
        if ([XingYuSetupNative]::VerifySessionPipeAndPing($normExe, $RequireElevated, $remMs)) {
            return $true
        }
        $sleepMs = [int][Math]::Min(120, [Math]::Max(0, $budgetMs - [int]$sw.ElapsedMilliseconds))
        if ($sleepMs -gt 0) {
            Start-Sleep -Milliseconds $sleepMs
        }
    }
    return $false
}

switch ($Action) {
    'StopProcesses' {
        $normApp = Get-NormalizedDir $AppDir
        if (-not $normApp) { exit 0 }
        # WIN02-A: Single-handle Win32 verification + termination + exit confirmation (blocks install if identity unverifiable)
        $err = [XingYuSetupNative]::StopAndVerifyAppProcesses($normApp, $false)
        if (-not [string]::IsNullOrEmpty($err)) {
            [Console]::Error.WriteLine("StopProcesses failed: $err")
            exit 1
        }
        exit 0
    }

    'StopProcessesForce' {
        $normApp = Get-NormalizedDir $AppDir
        if (-not $normApp) { exit 0 }
        # WIN04: Post-copy / rollback stop tries 2s graceful flush if reachable, then terminates uninitialized respawns cleanly.
        $err = [XingYuSetupNative]::StopAndVerifyAppProcesses($normApp, $true)
        if (-not [string]::IsNullOrEmpty($err)) {
            [Console]::Error.WriteLine("StopProcessesForce failed: $err")
            exit 1
        }
        exit 0
    }

    'SetupTask' {
        if ([string]::IsNullOrWhiteSpace($AppDir)) { throw 'AppDir is required for SetupTask' }
        $serverExe = Join-Path $AppDir 'XingYuServer.exe'
        if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
            throw "XingYuServer.exe not found at $serverExe"
        }
        # WIN03-J6: Distinguish task registration failure (20), task start failure (21), and pipe ping timeout (22)!
        try {
            $act = New-ScheduledTaskAction -Execute $serverExe -WorkingDirectory $AppDir
            $trg = New-ScheduledTaskTrigger -AtLogOn
            $pri = New-ScheduledTaskPrincipal -GroupId 'BUILTIN\Users' -RunLevel Highest
            $set = New-ScheduledTaskSettingsSet `
                -AllowStartIfOnBatteries `
                -DontStopIfGoingOnBatteries `
                -ExecutionTimeLimit ([TimeSpan]::Zero) `
                -MultipleInstances IgnoreNew
            Register-ScheduledTask `
                -TaskName 'XingYuIME_Server' `
                -Action $act `
                -Trigger $trg `
                -Principal $pri `
                -Settings $set `
                -Force `
                -ErrorAction Stop | Out-Null
        } catch {
            [Console]::Error.WriteLine("SetupTask register failed: $($_.Exception.Message)")
            exit 20
        }
        Stop-ScheduledTask -TaskName 'XingYuIME_Server' -ErrorAction SilentlyContinue
        try {
            Start-ScheduledTask -TaskName 'XingYuIME_Server' -ErrorAction Stop
        } catch {
            [Console]::Error.WriteLine("SetupTask start failed: $($_.Exception.Message)")
            exit 21
        }
        # WIN03-A/B: Verify exact current-session pipe server PID, path, elevated token, and live IPC v2 Ping!
        if (-not (Wait-ServerPipeReady $serverExe $true)) {
            [Console]::Error.WriteLine('XingYuServer failed elevated session-pipe Ping verification after SetupTask')
            exit 22
        }
        exit 0
    }

    'RemoveTask' {
        $allRootTasks = Get-ScheduledTask -TaskPath '\' -ErrorAction Stop
        $existing = $allRootTasks | Where-Object { $_.TaskName -eq 'XingYuIME_Server' }
        if ($existing) {
            Unregister-ScheduledTask -TaskName 'XingYuIME_Server' -TaskPath '\' -Confirm:$false -ErrorAction Stop
            $after = (Get-ScheduledTask -TaskPath '\' -ErrorAction Stop) | Where-Object { $_.TaskName -eq 'XingYuIME_Server' }
            if ($after) {
                throw 'Scheduled task XingYuIME_Server still exists after removal attempt.'
            }
        }
        exit 0
    }

    'BackupTask' {
        if ([string]::IsNullOrWhiteSpace($TaskBackupPath)) { throw 'TaskBackupPath is required for BackupTask' }
        $allRootTasks = Get-ScheduledTask -TaskPath '\' -ErrorAction Stop
        $existing = $allRootTasks | Where-Object { $_.TaskName -eq 'XingYuIME_Server' }
        $normApp = Get-NormalizedDir $AppDir
        $serverRunning = $false
        if ($normApp) {
            $serverRunning = [XingYuSetupNative]::IsAppServerRunningInCurrentSession($normApp)
        }
        if ($existing) {
            # WIN03-E: Check disabled state BEFORE Running so a disabled task with an active/running server
            # always restores the disabled XML AND restarts XingYuServer.exe directly instead of failing Start-ScheduledTask!
            $taskDisabled = ($existing.State -eq 'Disabled') -or ($null -ne $existing.Settings -and (-not $existing.Settings.Enabled))
            $wasRunning = ($existing.State -eq 'Running') -or $serverRunning
            if ($wasRunning -and $taskDisabled) {
                $stateLine = 'STATE=TASK_DISABLED_SERVER_RUNNING'
            } elseif ($wasRunning) {
                $stateLine = 'STATE=TASK_RUNNING'
            } else {
                $stateLine = 'STATE=TASK_READY'
            }
            $xml = Export-ScheduledTask -TaskName 'XingYuIME_Server' -TaskPath '\' -ErrorAction Stop
            [System.IO.File]::WriteAllText($TaskBackupPath, ($stateLine + "`n" + $xml), [System.Text.UTF8Encoding]::new($false))
        } else {
            $stateLine = if ($serverRunning) { 'STATE=NO_TASK_RUNNING' } else { 'STATE=NO_TASK_STOPPED' }
            [System.IO.File]::WriteAllText($TaskBackupPath, $stateLine, [System.Text.UTF8Encoding]::new($false))
        }
        exit 0
    }

    'RestoreTask' {
        if ([string]::IsNullOrWhiteSpace($TaskBackupPath) -or (-not (Test-Path -LiteralPath $TaskBackupPath -PathType Leaf))) {
            throw 'TaskBackupPath missing for RestoreTask'
        }
        $raw = [System.IO.File]::ReadAllText($TaskBackupPath, [System.Text.Encoding]::UTF8)
        $nlIdx = $raw.IndexOf("`n")
        $header = if ($nlIdx -ge 0) { $raw.Substring(0, $nlIdx).Trim() } else { $raw.Trim() }
        $xmlBody = if ($nlIdx -ge 0) { $raw.Substring($nlIdx + 1).Trim() } else { '' }
        if ($header -eq 'STATE=NO_TASK_RUNNING' -or $header -eq 'STATE=NO_TASK_STOPPED' -or $header -eq '__NO_TASK__') {
            $allRootTasks = Get-ScheduledTask -TaskPath '\' -ErrorAction Stop
            $existing = $allRootTasks | Where-Object { $_.TaskName -eq 'XingYuIME_Server' }
            if ($existing) {
                Unregister-ScheduledTask -TaskName 'XingYuIME_Server' -TaskPath '\' -Confirm:$false -ErrorAction Stop
                $after = (Get-ScheduledTask -TaskPath '\' -ErrorAction Stop) | Where-Object { $_.TaskName -eq 'XingYuIME_Server' }
                if ($after) {
                    throw 'Scheduled task XingYuIME_Server still exists after RestoreTask removal.'
                }
            }
        } elseif ($header -eq 'STATE=TASK_RUNNING' -or $header -eq 'STATE=TASK_READY' -or $header -eq 'STATE=TASK_DISABLED_SERVER_RUNNING') {
            if ([string]::IsNullOrWhiteSpace($xmlBody)) {
                throw 'Backed-up task XML is empty in RestoreTask'
            }
            Register-ScheduledTask -Xml $xmlBody -TaskName 'XingYuIME_Server' -TaskPath '\' -Force -ErrorAction Stop | Out-Null
            $after = (Get-ScheduledTask -TaskPath '\' -ErrorAction Stop) | Where-Object { $_.TaskName -eq 'XingYuIME_Server' }
            if (-not $after) {
                throw 'Scheduled task XingYuIME_Server missing after RestoreTask registration.'
            }
        } else {
            throw "Unrecognized task backup state header: $header"
        }
        exit 0
    }

    'RestartRestoredServer' {
        if ([string]::IsNullOrWhiteSpace($AppDir)) { throw 'AppDir is required for RestartRestoredServer' }
        if ([string]::IsNullOrWhiteSpace($TaskBackupPath) -or (-not (Test-Path -LiteralPath $TaskBackupPath -PathType Leaf))) {
            throw 'TaskBackupPath missing for RestartRestoredServer'
        }
        $raw = [System.IO.File]::ReadAllText($TaskBackupPath, [System.Text.Encoding]::UTF8)
        $nlIdx = $raw.IndexOf("`n")
        $header = if ($nlIdx -ge 0) { $raw.Substring(0, $nlIdx).Trim() } else { $raw.Trim() }
        $serverExe = Join-Path $AppDir 'XingYuServer.exe'
        if ($header -eq 'STATE=TASK_RUNNING') {
            if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
                throw "Restored XingYuServer.exe not found at $serverExe"
            }
            Start-ScheduledTask -TaskName 'XingYuIME_Server' -TaskPath '\' -ErrorAction Stop
            if (-not (Wait-ServerPipeReady $serverExe $true)) {
                throw 'Restored XingYuIME_Server task failed elevated session-pipe Ping verification after rollback'
            }
        } elseif ($header -eq 'STATE=NO_TASK_RUNNING' -or $header -eq 'STATE=TASK_DISABLED_SERVER_RUNNING') {
            if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
                throw "Restored XingYuServer.exe not found at $serverExe"
            }
            Start-Process -FilePath $serverExe -WorkingDirectory $AppDir -ErrorAction Stop
            if (-not (Wait-ServerPipeReady $serverExe $false)) {
                throw 'Restored XingYuServer.exe failed session-pipe Ping verification after rollback'
            }
        }
        exit 0
    }

    'StartServerDirect' {
        if ([string]::IsNullOrWhiteSpace($AppDir)) { throw 'AppDir is required for StartServerDirect' }
        $serverExe = Join-Path $AppDir 'XingYuServer.exe'
        if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
            throw "XingYuServer.exe not found at $serverExe"
        }
        # WIN03-B: Installer itself runs elevated (PrivilegesRequired=admin), so direct-launched server must ALSO pass
        # exact session-pipe + image path + elevated token + live IPC v2 Ping verification!
        Start-Process -FilePath $serverExe -WorkingDirectory $AppDir -ErrorAction Stop
        if (-not (Wait-ServerPipeReady $serverExe $true)) {
            throw 'XingYuServer failed elevated session-pipe Ping verification after StartServerDirect'
        }
        exit 0
    }
}
