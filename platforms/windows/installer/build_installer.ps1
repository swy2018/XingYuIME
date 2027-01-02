param(
    [string]$Version = "1.4.8",
    [string]$StagingDir = "",
    [string]$OutputDir = ""
)

$ErrorActionPreference = 'Stop'
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path

if (-not $StagingDir) { $StagingDir = Join-Path $RepoRoot 'dist-win' }
if (-not $OutputDir)  { $OutputDir  = Join-Path $RepoRoot 'dist-installer' }

Write-Host "=== Staging Windows unified runtime -> $StagingDir ===" -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path (Join-Path $StagingDir 'x86') | Out-Null
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

function Resolve-BuildArtifact([string[]]$Candidates, [string]$Label) {
    foreach ($c in $Candidates) {
        if (Test-Path $c -PathType Leaf) { return $c }
    }
    throw "Missing build artifact for $Label. Checked: $($Candidates -join ', ')"
}

$ffiDll   = Resolve-BuildArtifact @("$RepoRoot\target\release\xingyu_ffi.dll") "xingyu_ffi.dll"
$srvExe   = Resolve-BuildArtifact @("$RepoRoot\platforms\windows\build\Release\XingYuServer.exe", "$RepoRoot\platforms\windows\build\XingYuServer.exe") "XingYuServer.exe"
$tsf64     = Resolve-BuildArtifact @("$RepoRoot\platforms\windows\build\Release\XingYuTSF.dll", "$RepoRoot\platforms\windows\build\XingYuTSF.dll") "XingYuTSF.dll (x64)"
$tsfCore64 = Resolve-BuildArtifact @("$RepoRoot\platforms\windows\build\Release\XingYuTSFCore.dll", "$RepoRoot\platforms\windows\build\XingYuTSFCore.dll") "XingYuTSFCore.dll (x64)"
$tsf86     = Resolve-BuildArtifact @("$RepoRoot\platforms\windows\build_x86\Release\XingYuTSF.dll", "$RepoRoot\platforms\windows\build_x86\XingYuTSF.dll") "XingYuTSF.dll (x86)"
$tsfCore86 = Resolve-BuildArtifact @("$RepoRoot\platforms\windows\build_x86\Release\XingYuTSFCore.dll", "$RepoRoot\platforms\windows\build_x86\XingYuTSFCore.dll") "XingYuTSFCore.dll (x86)"
$studio   = Resolve-BuildArtifact @("$RepoRoot\apps\xingyu-studio\src-tauri\target\release\xingyu-studio.exe") "xingyu-studio.exe"
$iconFile = Resolve-BuildArtifact @("$RepoRoot\assets\icons\xingyu.ico") "xingyu.ico"

Copy-Item -Force $ffiDll   (Join-Path $StagingDir 'xingyu_ffi.dll')
Copy-Item -Force $srvExe   (Join-Path $StagingDir 'XingYuServer.exe')
Copy-Item -Force $tsf64     (Join-Path $StagingDir 'XingYuTSF.dll')
Copy-Item -Force $tsfCore64 (Join-Path $StagingDir 'XingYuTSFCore.dll')
Copy-Item -Force $tsf86     (Join-Path $StagingDir 'x86\XingYuTSF.dll')
Copy-Item -Force $tsfCore86 (Join-Path $StagingDir 'x86\XingYuTSFCore.dll')
Copy-Item -Force $studio   (Join-Path $StagingDir 'xingyu-studio.exe')
Copy-Item -Force $iconFile (Join-Path $StagingDir 'xingyu.ico')
Copy-Item -Force (Join-Path $RepoRoot 'LICENSE')                (Join-Path $StagingDir 'LICENSE')
Copy-Item -Force (Join-Path $RepoRoot 'PRIVACY.md')             (Join-Path $StagingDir 'PRIVACY.md')
Copy-Item -Force (Join-Path $RepoRoot 'THIRD_PARTY_NOTICES.md') (Join-Path $StagingDir 'THIRD_PARTY_NOTICES.md')

# CI01: Built-in Track A monolingual voice bundle (base_zh + base_en + base_ja + verified sherpa-onnx runtime) is REQUIRED!
$voiceBuiltinSrc = Join-Path $RepoRoot 'assets\voice_builtin'
if (-not (Test-Path $voiceBuiltinSrc -PathType Container)) {
    throw "Missing required built-in Track A voice bundle at $voiceBuiltinSrc. Run scripts/stage_voice_builtin.ps1 -Platform windows first."
}
foreach ($mid in @('base_zh', 'base_en', 'base_ja')) {
    $mf = Join-Path $voiceBuiltinSrc "models\$mid\.xingyu_manifest.sha256"
    if (-not (Test-Path $mf -PathType Leaf)) {
        throw "Missing verified built-in voice model manifest: $mf"
    }
}
$hasSherpaDll = (Get-ChildItem (Join-Path $voiceBuiltinSrc 'runtime') -Recurse -File -Filter 'sherpa-onnx-c-api.dll' -ErrorAction SilentlyContinue | Measure-Object).Count -gt 0
$hasOrtDll = (Get-ChildItem (Join-Path $voiceBuiltinSrc 'runtime') -Recurse -File -Filter 'onnxruntime.dll' -ErrorAction SilentlyContinue | Measure-Object).Count -gt 0
if (-not ($hasSherpaDll -and $hasOrtDll)) {
    throw "Missing required sherpa-onnx / onnxruntime DLLs in $voiceBuiltinSrc\runtime"
}
$voiceBuiltinDst = Join-Path $StagingDir 'voice_builtin'
if (Test-Path $voiceBuiltinDst) { Remove-Item -Recurse -Force $voiceBuiltinDst }
Copy-Item -Recurse -Force $voiceBuiltinSrc $voiceBuiltinDst
Write-Host "Staged & verified built-in Track A voice bundle -> $voiceBuiltinDst" -ForegroundColor Green

# Locate Inno Setup 6 compiler (ISCC.exe)
$isccCandidates = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
)
$iscc = $isccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source }
}
if (-not $iscc) {
    throw "Inno Setup 6 (ISCC.exe) not found! Install Inno Setup 6 or run on GitHub Actions windows-latest."
}

if ($Version -notmatch '^(\d+\.\d+\.\d+)(?:-[0-9A-Za-z.-]+)?$') {
    throw "Invalid semantic version '$Version' (expected e.g. 1.0.0 or 1.0.0-rc.1)"
}
$NumericVersion = $Matches[1]

$issFile = Join-Path $PSScriptRoot 'XingYuIME.iss'
Write-Host "=== Compiling Inno Setup Installer (v$Version) via $iscc ===" -ForegroundColor Cyan
& $iscc "/DMyAppVersion=$Version" "/DMyAppNumericVersion=$NumericVersion" "/DStagingDir=$StagingDir" "/DOutputDir=$OutputDir" $issFile
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$exePath = Join-Path $OutputDir "XingYuIME-$Version-Setup-x64.exe"
if (-not (Test-Path $exePath)) { throw "Expected installer not found at $exePath" }

$hash = (Get-FileHash -Algorithm SHA256 -Path $exePath).Hash.ToLowerInvariant()
"$hash  $(Split-Path -Leaf $exePath)" | Set-Content -Encoding ASCII -NoNewline "$exePath.sha256"

$fi = Get-Item $exePath
Write-Host ("=== PASS: Built {0} ({1:N2} MB) SHA256={2} ===" -f $fi.Name, ($fi.Length / 1MB), $hash) -ForegroundColor Green
