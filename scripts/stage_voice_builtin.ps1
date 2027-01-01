param(
    [ValidateSet("windows", "macos", "android")]
    [string]$Platform = "windows",
    [string]$OutDir = "",
    [string]$CacheDir = ""
)

$ErrorActionPreference = 'Stop'
if ($Platform -eq 'macos') {
    throw "For macOS builds (which place signed sherpa-onnx dylibs in Contents/Frameworks and model archives in Contents/Resources/voice_builtin/models/archives), run bash scripts/stage_voice_builtin.sh macos on macOS."
}
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $OutDir) {
    if ($Platform -eq 'android') {
        $OutDir = Join-Path $RepoRoot 'platforms\android\app\src\main\assets\voice_builtin'
    } else {
        $OutDir = Join-Path $RepoRoot 'assets\voice_builtin'
    }
}
$OutDir = if ([System.IO.Path]::IsPathRooted($OutDir)) {
    [System.IO.Path]::GetFullPath($OutDir)
} else {
    [System.IO.Path]::GetFullPath((Join-Path $PWD.Path $OutDir))
}
if (-not $CacheDir) { $CacheDir = Join-Path $env:LOCALAPPDATA 'XingYuIME\voice_builtin_cache' }
$CacheDir = if ([System.IO.Path]::IsPathRooted($CacheDir)) {
    [System.IO.Path]::GetFullPath($CacheDir)
} else {
    [System.IO.Path]::GetFullPath((Join-Path $PWD.Path $CacheDir))
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null

$Models = @(
    @{
        Id = 'base_zh'
        File = 'sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2'
        Size = 99905420
        Sha256 = '6495d4240f66bcdd2bbbbfefaa687c463150d467854001270934e88940b733c1'
    },
    @{
        Id = 'base_en'
        File = 'sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2'
        Size = 29858559
        Sha256 = '9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d'
    },
    @{
        Id = 'base_ja'
        File = 'sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2'
        Size = 47889565
        Sha256 = '880305c9a6c33572ab269ff9731977ea42ca34c8cffcdd5d99558a9ea2b47cc2'
    }
)

$WinRuntime = @{
    File = 'sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-no-tts-lib.tar.bz2'
    Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-no-tts-lib.tar.bz2'
    Size = 8477986
    Sha256 = 'cb82aa455d4058ab68b64ba0db79f35aabc407c93b679608116555ea1b6a18ae'
}

$MacRuntime = @{
    File = 'sherpa-onnx-v2.0.4-osx-universal2-shared-no-tts-lib.tar.bz2'
    Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-universal2-shared-no-tts-lib.tar.bz2'
    Size = 20060312
    Sha256 = '0f39ddf8f652b8753547c54e649190fdb406feb700e6c65df3ce0b19b30ebaa0'
}

function Test-VerifiedFile([string]$Path, [long]$ExpectedSize, [string]$ExpectedSha) {
    if (-not (Test-Path $Path -PathType Leaf)) { return $false }
    if ((Get-Item $Path).Length -ne $ExpectedSize) { return $false }
    $h = (Get-FileHash -Algorithm SHA256 -Path $Path).Hash.ToLowerInvariant()
    return ($h -eq $ExpectedSha.ToLowerInvariant())
}

function Ensure-VerifiedArchive([hashtable]$Spec, [string[]]$ExtraReuseDirs) {
    $dest = Join-Path $CacheDir $Spec.File
    if (Test-VerifiedFile $dest $Spec.Size $Spec.Sha256) {
        Write-Host "[CACHE HIT] $($Spec.File)" -ForegroundColor Green
        return $dest
    }
    foreach ($d in $ExtraReuseDirs) {
        if (-not $d) { continue }
        $cand = Join-Path $d $Spec.File
        if (Test-VerifiedFile $cand $Spec.Size $Spec.Sha256) {
            Write-Host "[REUSE] $cand -> $dest" -ForegroundColor Green
            Copy-Item -Force $cand $dest
            return $dest
        }
    }
    $part = "$dest.part"
    Write-Host "[DOWNLOAD] $($Spec.File) ($('{0:N1}' -f ($Spec.Size / 1MB)) MB)..." -ForegroundColor Cyan
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        & curl.exe --fail --location --retry 3 --retry-delay 2 --connect-timeout 20 --max-time 600 -C - -o $part $Spec.Url
        if ($LASTEXITCODE -eq 0 -and (Test-VerifiedFile $part $Spec.Size $Spec.Sha256)) {
            Move-Item -Force $part $dest
            Write-Host "[VERIFIED] $($Spec.File) SHA-256 OK" -ForegroundColor Green
            return $dest
        }
        Remove-Item -Force $part -ErrorAction SilentlyContinue
        Write-Host "[RETRY $attempt/3] $($Spec.File) download/hash mismatch" -ForegroundColor Yellow
    }
    throw "Failed to download and verify $($Spec.File)"
}

function Extract-TarBz2Clean([string]$ArchivePath, [string]$DestDir) {
    $stage = "$DestDir.stage_$([guid]::NewGuid().ToString('N'))"
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    try {
        & tar.exe -xjf $ArchivePath -C $stage
        if ($LASTEXITCODE -ne 0) { throw "tar.exe failed extracting $ArchivePath (exit $LASTEXITCODE)" }
        if (Test-Path $DestDir) { Remove-Item -Recurse -Force $DestDir }
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $DestDir) | Out-Null
        Move-Item -Force $stage $DestDir
    } finally {
        if (Test-Path $stage) { Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue }
    }
}

# AND01: Android AAPT2 strips dotfiles from assets/ by default; use non-hidden xingyu_manifest.sha256 on Android.
$ManifestFileName = if ($Platform -eq 'android') { 'xingyu_manifest.sha256' } else { '.xingyu_manifest.sha256' }

function Write-ModelManifest([string]$Dir, [string]$ArchiveSha256, [string]$ManifestName) {
    $resolvedDir = (Resolve-Path $Dir).Path.TrimEnd('\', '/')
    Remove-Item -Force (Join-Path $resolvedDir '.xingyu_manifest.sha256') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $resolvedDir 'xingyu_manifest.sha256') -ErrorAction SilentlyContinue
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("# archive-sha256: $($ArchiveSha256.ToLowerInvariant())")
    $files = @(Get-ChildItem -Path $resolvedDir -Recurse -File | Where-Object {
        $_.Name -ne '.xingyu_manifest.sha256' -and $_.Name -ne 'xingyu_manifest.sha256'
    } | Sort-Object FullName)
    if ($files.Count -eq 0) {
        throw "Write-ModelManifest: no model files found in $resolvedDir"
    }
    foreach ($f in $files) {
        $rel = [System.IO.Path]::GetRelativePath($resolvedDir, $f.FullName) -replace '\\', '/'
        $sha = (Get-FileHash -Algorithm SHA256 -Path $f.FullName).Hash.ToLowerInvariant()
        $lines.Add("$($f.Length) $sha $rel")
    }
    $mf = Join-Path $resolvedDir $ManifestName
    [System.IO.File]::WriteAllText($mf, (($lines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))

    # AND01: Post-write self-verification ensuring EVERY manifest entry resolves cleanly inside $resolvedDir with exact byte size.
    $rootPrefix = $resolvedDir + [System.IO.Path]::DirectorySeparatorChar
    $seenRel = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($rawLine in (Get-Content -Path $mf -Encoding UTF8)) {
        $t = $rawLine.Trim()
        if (-not $t -or $t.StartsWith('#')) { continue }
        $parts = $t.Split(' ', 3)
        if ($parts.Length -ne 3) {
            throw "Manifest self-check failed in ${mf}: malformed line '$t'"
        }
        $entrySize = [long]$parts[0]
        $entrySha = $parts[1]
        $entryRel = $parts[2]
        if ($entrySize -lt 0 -or $entrySha -notmatch '^[0-9a-fA-F]{64}$') {
            throw "Manifest self-check failed in ${mf}: invalid size/hash on '$t'"
        }
        if ([string]::IsNullOrWhiteSpace($entryRel) -or $entryRel.StartsWith('/') -or $entryRel.Contains('\') -or
            [System.IO.Path]::IsPathRooted($entryRel) -or ($entryRel.Split('/') | Where-Object { $_ -eq '' -or $_ -eq '.' -or $_ -eq '..' }).Count -gt 0) {
            throw "Manifest self-check failed in ${mf}: invalid relative path '$entryRel'"
        }
        if (-not $seenRel.Add($entryRel)) {
            throw "Manifest self-check failed in ${mf}: duplicate relative path '$entryRel'"
        }
        $targetPath = [System.IO.Path]::GetFullPath((Join-Path $resolvedDir ($entryRel -replace '/', [System.IO.Path]::DirectorySeparatorChar)))
        if (-not $targetPath.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Manifest self-check failed in ${mf}: path escapes model dir '$entryRel'"
        }
        if (-not (Test-Path -LiteralPath $targetPath -PathType Leaf)) {
            throw "Manifest self-check failed in ${mf}: missing file '$entryRel' ($targetPath)"
        }
        $actualSize = (Get-Item -LiteralPath $targetPath).Length
        if ($actualSize -ne $entrySize) {
            throw "Manifest self-check failed in ${mf}: size mismatch for '$entryRel' (expected $entrySize, actual $actualSize)"
        }
    }
    if ($seenRel.Count -ne $files.Count) {
        throw "Manifest self-check failed in ${mf}: entry count $($seenRel.Count) != file count $($files.Count)"
    }
}

function Test-ModelManifest([string]$Dir, [string]$ExpectedArchiveSha, [string]$ManifestName) {
    if (-not (Test-Path -LiteralPath $Dir -PathType Container)) { return $false }
    $resolvedDir = (Resolve-Path -LiteralPath $Dir).Path.TrimEnd('\', '/')
    $mf = Join-Path $resolvedDir $ManifestName
    if (-not (Test-Path -LiteralPath $mf -PathType Leaf)) { return $false }
    $raw = Get-Content -Path $mf -Encoding UTF8
    $wantArch = $ExpectedArchiveSha.ToLowerInvariant()
    $gotArch = ''
    $expected = @{}
    foreach ($line in $raw) {
        $t = $line.Trim()
        if (-not $t) { continue }
        if ($t.StartsWith('# archive-sha256:')) {
            $gotArch = $t.Substring(17).Trim().ToLowerInvariant()
            continue
        }
        if ($t.StartsWith('#')) { continue }
        $parts = $t.Split(' ', 3)
        if ($parts.Length -ne 3) { return $false }
        $rel = $parts[2]
        if ([string]::IsNullOrWhiteSpace($rel) -or $rel.StartsWith('/') -or $rel.Contains('\') -or
            [System.IO.Path]::IsPathRooted($rel) -or ($rel.Split('/') | Where-Object { $_ -eq '' -or $_ -eq '.' -or $_ -eq '..' }).Count -gt 0) {
            return $false
        }
        if ($expected.ContainsKey($rel)) { return $false }
        $sz = 0L
        if (-not [long]::TryParse($parts[0], [ref]$sz) -or $sz -lt 0) { return $false }
        if ($parts[1] -notmatch '^[0-9a-fA-F]{64}$') { return $false }
        $expected[$rel] = @{ Size = $sz; Sha = $parts[1].ToLowerInvariant() }
    }
    if ($gotArch -ne $wantArch -or $expected.Count -eq 0) { return $false }
    $mfFull = [System.IO.Path]::GetFullPath($mf)
    $actual = @(Get-ChildItem -Path $resolvedDir -Recurse -File | Where-Object { $_.FullName -ne $mfFull })
    if ($actual.Count -ne $expected.Count) { return $false }
    foreach ($f in $actual) {
        $rel = [System.IO.Path]::GetRelativePath($resolvedDir, $f.FullName) -replace '\\', '/'
        if (-not $expected.ContainsKey($rel)) { return $false }
        $exp = $expected[$rel]
        if ($f.Length -ne $exp.Size) { return $false }
        $sha = (Get-FileHash -Algorithm SHA256 -Path $f.FullName).Hash.ToLowerInvariant()
        if ($sha -ne $exp.Sha) { return $false }
    }
    return $true
}

$reuseDirs = @(
    (Join-Path $env:LOCALAPPDATA 'XingYuIME\voice_asr\downloads'),
    (Join-Path $env:LOCALAPPDATA 'XingYuIME\voice_asr\runtime\archives')
)

foreach ($m in $Models) {
    $arc = Ensure-VerifiedArchive $m $reuseDirs
    $mdir = Join-Path $OutDir ("models\" + $m.Id)
    if (Test-ModelManifest $mdir $m.Sha256 $ManifestFileName) {
        Write-Host "[SKIP EXTRACT] $($m.Id) manifest verified at $mdir" -ForegroundColor Green
    } else {
        Write-Host "[EXTRACT] $($m.Id) -> $mdir" -ForegroundColor Cyan
        Extract-TarBz2Clean $arc $mdir
        Write-ModelManifest $mdir $m.Sha256 $ManifestFileName
        if (-not (Test-ModelManifest $mdir $m.Sha256 $ManifestFileName)) {
            throw "Post-extract manifest verification failed for $($m.Id)"
        }
    }
}

if ($Platform -eq 'windows') {
    $rtArc = Ensure-VerifiedArchive $WinRuntime $reuseDirs
    $arcDstDir = Join-Path $OutDir 'runtime\archives'
    New-Item -ItemType Directory -Force -Path $arcDstDir | Out-Null
    $arcDst = Join-Path $arcDstDir $WinRuntime.File
    if (-not (Test-VerifiedFile $arcDst $WinRuntime.Size $WinRuntime.Sha256)) {
        Copy-Item -Force $rtArc $arcDst
    }
    $shaPrefix = $WinRuntime.Sha256.Substring(0, 16)
    $immDir = Join-Path $OutDir ("runtime\sherpa-$shaPrefix")
    $hasDll = (Test-Path $immDir) -and
        ((Get-ChildItem $immDir -Recurse -File -Filter 'sherpa-onnx-c-api.dll' -ErrorAction SilentlyContinue | Measure-Object).Count -gt 0) -and
        ((Get-ChildItem $immDir -Recurse -File -Filter 'onnxruntime.dll' -ErrorAction SilentlyContinue | Measure-Object).Count -gt 0)
    if (-not $hasDll) {
        Write-Host "[EXTRACT] sherpa-onnx Win x64 -> $immDir" -ForegroundColor Cyan
        Extract-TarBz2Clean $rtArc $immDir
    } else {
        Write-Host "[SKIP EXTRACT] sherpa-onnx Win x64 already staged at $immDir" -ForegroundColor Green
    }
} elseif ($Platform -eq 'macos') {
    throw "For macOS builds (which place signed sherpa-onnx dylibs in Contents/Frameworks and model archives in Contents/Resources/voice_builtin/models/archives), run scripts/stage_voice_builtin.sh macos on macOS."
}

$totalMb = ((Get-ChildItem $OutDir -Recurse -File | Measure-Object Length -Sum).Sum) / 1MB
Write-Host ("=== PASS: Built-in Track A voice bundle staged at {0} ({1:N1} MB) ===" -f $OutDir, $totalMb) -ForegroundColor Green
