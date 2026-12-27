param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('StopProcesses', 'SetupTask', 'RemoveTask', 'StartServerDirect')]
    [string]$Action,

    [string]$AppDir = ''
)

$ErrorActionPreference = 'Stop'

function Get-NormalizedDir([string]$Dir) {
    if ([string]::IsNullOrWhiteSpace($Dir)) { return '' }
    return [System.IO.Path]::GetFullPath($Dir).TrimEnd('\').ToLowerInvariant()
}

switch ($Action) {
    'StopProcesses' {
        $normApp = Get-NormalizedDir $AppDir
        if (-not $normApp) { exit 0 }
        $expectedExes = @(
            [System.IO.Path]::GetFullPath((Join-Path $normApp 'XingYuServer.exe')),
            [System.IO.Path]::GetFullPath((Join-Path $normApp 'xingyu-studio.exe'))
        )
        $procs = Get-CimInstance Win32_Process -Filter "Name = 'XingYuServer.exe' OR Name = 'xingyu-studio.exe'" -ErrorAction SilentlyContinue
        foreach ($p in $procs) {
            if (-not $p.ExecutablePath) { continue }
            $exeFull = [System.IO.Path]::GetFullPath($p.ExecutablePath)
            $matched = $false
            foreach ($exp in $expectedExes) {
                if ([System.String]::Equals($exeFull, $exp, [System.StringComparison]::OrdinalIgnoreCase)) {
                    $matched = $true
                    break
                }
            }
            if ($matched) {
                Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
            }
        }
        Start-Sleep -Milliseconds 500
        exit 0
    }

    'SetupTask' {
        if ([string]::IsNullOrWhiteSpace($AppDir)) { throw 'AppDir is required for SetupTask' }
        $serverExe = Join-Path $AppDir 'XingYuServer.exe'
        if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
            throw "XingYuServer.exe not found at $serverExe"
        }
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
        Start-ScheduledTask -TaskName 'XingYuIME_Server' -ErrorAction Stop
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

    'StartServerDirect' {
        if ([string]::IsNullOrWhiteSpace($AppDir)) { throw 'AppDir is required for StartServerDirect' }
        $serverExe = Join-Path $AppDir 'XingYuServer.exe'
        if (-not (Test-Path -LiteralPath $serverExe -PathType Leaf)) {
            throw "XingYuServer.exe not found at $serverExe"
        }
        Start-Process -FilePath $serverExe -WorkingDirectory $AppDir -ErrorAction Stop
        exit 0
    }
}
