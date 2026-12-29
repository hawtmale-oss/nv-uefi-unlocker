<#
.SYNOPSIS
    1-Click Windows Installer & Uninstaller for NV-TDP-UNLOCKER (Zero-Flash Up-to-150% TDP + Stage-2 OCP Suite).

.DESCRIPTION
    PowerShell 5.1+ compatible installer that:
      - Checks Python 3.9+ and NVIDIA GPU presence
      - Downloads official pinned VIX binaries (nvbios.exe v0.1.54, vbios-loader.exe v0.5.1)
        and optionally Stage-1 UEFI tools (nv-uefi-unlocker v2.3.0-rc6, ssdiag 0.9.13)
      - Strictly verifies SHA-256 checksums from upstream_releases.json (fails closed on mismatch!)
      - Installs suite scripts and 1-click launchers into %LOCALAPPDATA%\nv-tdp-unlocker\
      - Supports -SelfTest (AST syntax check + manifest validation + isolated temp-dir dry install)

.NOTES
    License: GPL-2.0-only
    Zero proprietary binaries are stored in this repository.
#>
[CmdletBinding()]
param(
    [string]$InstallDir = "",
    [ValidateSet("", "mild", "daily", "verified-500w", "extreme-150pct")]
    [string]$Preset = "",
    [int]$TdpPct = 0,
    [switch]$Allow150Pct,
    [switch]$IncludeUefiTools,
    [switch]$DryRun,
    [switch]$SelfTest,
    [switch]$SkipDownload,
    [switch]$Uninstall
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ScriptRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = Join-Path $env:LOCALAPPDATA 'nv-tdp-unlocker'
}

function Write-Step {
    param([string]$Message)
    Write-Host "[nv-tdp-unlocker] $Message" -ForegroundColor Cyan
}

function Get-ManifestData {
    param([string]$RootDir)
    $manifestPath = Join-Path $RootDir 'upstream_releases.json'
    if (-not (Test-Path -LiteralPath $manifestPath)) {
        throw "Required release manifest missing: $manifestPath"
    }
    $raw = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8
    $obj = $raw | ConvertFrom-Json
    if ($null -eq $obj.releases) {
        throw "Invalid upstream_releases.json: missing 'releases' section."
    }
    return $obj
}

function Get-Sha256Hex {
    param([string]$Path)
    $sha256 = [System.Security.Cryptography.SHA256]::Create()
    $stream = $null
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        $hash = $sha256.ComputeHash($stream)
        return [System.BitConverter]::ToString($hash).Replace('-', '').ToLowerInvariant()
    } finally {
        if ($null -ne $stream) {
            $stream.Dispose()
        }
        if ($null -ne $sha256) {
            $sha256.Dispose()
        }
    }
}

function Test-Sha256Strict {
    param(
        [string]$FilePath,
        [string]$ExpectedHash,
        [string]$Label
    )
    $normExpected = $ExpectedHash.Trim().ToLowerInvariant()
    if ($normExpected -notmatch '^[0-9a-f]{64}$') {
        throw "Invalid pinned SHA-256 format for $Label : $ExpectedHash"
    }
    if (-not (Test-Path -LiteralPath $FilePath)) {
        throw "File missing for SHA-256 check: $FilePath"
    }
    $actual = Get-Sha256Hex -Path $FilePath
    if ($actual -ne $normExpected) {
        throw "SHA-256 MISMATCH for $Label! Expected $normExpected, got $actual. Refusing to continue."
    }
    return $actual
}

function Find-PythonCommand {
    $candidates = @('python', 'python3', 'py')
    foreach ($cmd in $candidates) {
        $found = Get-Command $cmd -ErrorAction SilentlyContinue
        if ($null -ne $found) {
            try {
                if ($cmd -eq 'py') {
                    $verText = & $cmd -3 -c "import sys; print(f'{sys.version_info.major}.{sys.version_info.minor}')" 2>$null
                } else {
                    $verText = & $cmd -c "import sys; print(f'{sys.version_info.major}.{sys.version_info.minor}')" 2>$null
                }
                if ($LASTEXITCODE -eq 0 -and $verText -match '^(\d+)\.(\d+)$') {
                    $maj = [int]$Matches[1]
                    $min = [int]$Matches[2]
                    if ($maj -gt 3 -or ($maj -eq 3 -and $min -ge 9)) {
                        return @{ Command = $cmd; Version = "$maj.$min" }
                    }
                }
            } catch {
                continue
            }
        }
    }
    return $null
}

function Get-DetectedNvidiaGpus {
    try {
        $gpus = Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop |
            Where-Object { $_.Name -match 'NVIDIA' -or $_.PNPDeviceID -match 'VEN_10DE' }
        return @($gpus | ForEach-Object { $_.Name })
    } catch {
        return @()
    }
}

function Invoke-VerifiedDownload {
    param(
        [object]$ReleaseMeta,
        [string]$VendorDir,
        [switch]$IsDryRun
    )
    $filename = [string]$ReleaseMeta.filename
    $url = [string]$ReleaseMeta.url
    $expectedSha = [string]$ReleaseMeta.sha256
    $destPath = Join-Path $VendorDir $filename

    if (Test-Path -LiteralPath $destPath) {
        $existing = Get-Sha256Hex -Path $destPath
        if ($existing -eq $expectedSha.ToLowerInvariant()) {
            Write-Step "Cached $filename verified (SHA-256 OK)."
            return $destPath
        }
        Write-Warning "Cached $filename hash mismatch; re-downloading official release."
    }

    if ($IsDryRun) {
        Write-Step "[DRY-RUN] Would download $url -> $destPath and verify SHA-256 $expectedSha"
        return $destPath
    }

    New-Item -ItemType Directory -Force -Path $VendorDir | Out-Null
    $tmpPath = "$destPath.download"
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    } catch {
        # Best effort on older .NET runtimes
    }

    try {
        Write-Step "Downloading official $filename ($($ReleaseMeta.repo) $($ReleaseMeta.tag))..."
        Invoke-WebRequest -Uri $url -OutFile $tmpPath -UseBasicParsing
        Test-Sha256Strict -FilePath $tmpPath -ExpectedHash $expectedSha -Label $filename | Out-Null
        Move-Item -LiteralPath $tmpPath -Destination $destPath -Force
        Write-Step "Verified $filename SHA-256 ($expectedSha)."
        return $destPath
    } catch {
        if (Test-Path -LiteralPath $tmpPath) {
            Remove-Item -LiteralPath $tmpPath -Force -ErrorAction SilentlyContinue
        }
        throw
    }
}

function Write-Utf8LfFile {
    param(
        [string]$Path,
        [string]$Content
    )
    $normalized = $Content -replace "`r`n", "`n"
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $normalized, $utf8NoBom)
}

function New-SuiteLaunchers {
    param([string]$TargetDir)

    $suiteBat = @"
@echo off
setlocal
cd /d "%~dp0"
python "%~dp0nv_unlock_suite.py" --vendor-dir "%~dp0vendor" %*
if errorlevel 1 pause
"@
    Write-Utf8LfFile -Path (Join-Path $TargetDir 'START-NV-UNLOCK-SUITE.bat') -Content $suiteBat

    $inspectBat = @"
@echo off
setlocal
cd /d "%~dp0"
python "%~dp0nv_tdp_unlocker.py" --inspect --vix-dir "%~dp0vendor" %*
echo.
pause
"@
    Write-Utf8LfFile -Path (Join-Path $TargetDir 'Inspect-GPU-Power.bat') -Content $inspectBat

    $wizardBat = @"
@echo off
setlocal
cd /d "%~dp0"
python "%~dp0nv_unlock_suite.py" --vendor-dir "%~dp0vendor" %*
echo.
pause
"@
    Write-Utf8LfFile -Path (Join-Path $TargetDir 'Run-TDP-Wizard.bat') -Content $wizardBat

    $uninstallBat = @"
@echo off
setlocal
echo ============================================================
echo  Uninstall NV-TDP-UNLOCKER and Restore Stock VBIOS
echo ============================================================
if exist "%~dp0vendor\vbios-loader.exe" (
    echo Removing VIX registry override if present...
    "%~dp0vendor\vbios-loader.exe" unload --gpu 0
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Uninstall -InstallDir "%~dp0."
echo.
pause
"@
    Write-Utf8LfFile -Path (Join-Path $TargetDir 'Uninstall-Restore-Stock.bat') -Content $uninstallBat
}

function Invoke-Install {
    param(
        [string]$TargetDir,
        [switch]$IsDryRun,
        [switch]$NoDownload,
        [switch]$WithUefi
    )
    $manifest = Get-ManifestData -RootDir $ScriptRoot

    $py = Find-PythonCommand
    if ($null -eq $py) {
        throw "Python 3.9+ is required on PATH. Install Python 3 from https://www.python.org/downloads/windows/ and retry."
    }
    Write-Step "Python $($py.Version) detected ($($py.Command))."

    $gpus = @(Get-DetectedNvidiaGpus)
    if ($gpus.Count -gt 0) {
        Write-Step ("Detected NVIDIA GPU(s): " + ($gpus -join '; '))
    } else {
        Write-Warning "No NVIDIA GPU detected via WMI (continuing for offline/dry-run install)."
    }

    $coreFiles = @(
        'nv_tdp_unlocker.py',
        'nv_unlock_suite.py',
        'upstream_releases.json',
        'install.ps1',
        'README.md'
    )
    $optionalFiles = @(
        'ga102_silicon_tuner.py',
        'LICENSE',
        (Join-Path 'docs' 'SAFETY.md')
    )

    if ($IsDryRun) {
        Write-Step "[DRY-RUN] Would install suite files into: $TargetDir"
    } else {
        New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
        New-Item -ItemType Directory -Force -Path (Join-Path $TargetDir 'vendor') | Out-Null
        foreach ($rel in $coreFiles) {
            $src = Join-Path $ScriptRoot $rel
            if (-not (Test-Path -LiteralPath $src)) {
                throw "Missing required source file: $src"
            }
            $dst = Join-Path $TargetDir $rel
            $dstParent = Split-Path -Parent $dst
            New-Item -ItemType Directory -Force -Path $dstParent | Out-Null
            Copy-Item -LiteralPath $src -Destination $dst -Force
        }
        foreach ($rel in $optionalFiles) {
            $src = Join-Path $ScriptRoot $rel
            if (Test-Path -LiteralPath $src) {
                $dst = Join-Path $TargetDir $rel
                $dstParent = Split-Path -Parent $dst
                New-Item -ItemType Directory -Force -Path $dstParent | Out-Null
                Copy-Item -LiteralPath $src -Destination $dst -Force
            }
        }
        New-SuiteLaunchers -TargetDir $TargetDir
        Write-Step "Installed scripts and 1-click launchers into $TargetDir"
    }

    $vendorDir = Join-Path $TargetDir 'vendor'
    if (-not $NoDownload) {
        $keysToFetch = @('nvbios', 'vbios_loader')
        if ($WithUefi) {
            $keysToFetch += @('nv_uefi_unlocker', 'ssdiag')
        }
        foreach ($k in $keysToFetch) {
            $meta = $manifest.releases.$k
            Invoke-VerifiedDownload -ReleaseMeta $meta -VendorDir $vendorDir -IsDryRun:$IsDryRun | Out-Null
        }
    } else {
        Write-Step "Skipped external binary downloads (-SkipDownload)."
    }

    # Optional immediate dry-run preview if user passed -Preset or -TdpPct
    if (-not [string]::IsNullOrWhiteSpace($Preset) -or $TdpPct -gt 0) {
        if ($TdpPct -gt 0 -and ($TdpPct -lt 100 -or $TdpPct -gt 150)) {
            throw "REFUSED: -TdpPct $TdpPct is outside hard-clamped [100, 150] range."
        }
        Write-Step "Preset/TDP preview requested (Preset='$Preset', TdpPct=$TdpPct, DryRun=$IsDryRun)."
        Write-Step "Run START-NV-UNLOCK-SUITE.bat or nv_tdp_unlocker.py --dump-rom stock.rom to inspect and preview your card's ROM."
    }
}

function Invoke-Uninstall {
    param(
        [string]$TargetDir,
        [switch]$IsDryRun
    )
    if ($IsDryRun) {
        Write-Step "[DRY-RUN] Would remove installation directory: $TargetDir"
        return
    }
    if (Test-Path -LiteralPath $TargetDir) {
        Write-Step "Removing installation directory: $TargetDir"
        Remove-Item -LiteralPath $TargetDir -Recurse -Force
        Write-Step "Uninstall complete. Reboot Windows if you just unloaded a VIX override."
    } else {
        Write-Step "Install directory not present ($TargetDir); nothing to remove."
    }
}

function Invoke-SelfTest {
    Write-Step "Running install.ps1 -SelfTest (zero system/registry/GPU modifications)..."

    # 1. PowerShell AST syntax check on this script itself
    $tokens = $null
    $errors = $null
    $selfPath = $MyInvocation.ScriptName
    if ([string]::IsNullOrWhiteSpace($selfPath)) {
        $selfPath = Join-Path $ScriptRoot 'install.ps1'
    }
    [System.Management.Automation.Language.Parser]::ParseFile($selfPath, [ref]$tokens, [ref]$errors) | Out-Null
    if ($errors.Count -gt 0) {
        $msgs = ($errors | ForEach-Object { $_.Message }) -join '; '
        throw "PowerShell AST parse errors: $msgs"
    }
    Write-Step "AST syntax check PASSED (0 errors)."

    # 2. Validate pinned SHA-256 table in upstream_releases.json
    $manifest = Get-ManifestData -RootDir $ScriptRoot
    foreach ($k in @('nvbios', 'vbios_loader', 'nv_uefi_unlocker', 'ssdiag')) {
        $meta = $manifest.releases.$k
        if ($null -eq $meta) {
            throw "Missing release entry '$k' in upstream_releases.json"
        }
        $sha = [string]$meta.sha256
        if ($sha -notmatch '^[0-9a-f]{64}$') {
            throw "Invalid SHA-256 for '$k': $sha"
        }
        if ([string]$meta.url -notlike 'https://github.com/*') {
            throw "Invalid URL for '$k': $($meta.url)"
        }
    }
    Write-Step "Pinned SHA-256 release table PASSED (4/4 verified format)."

    # 3. Verify SHA-256 tamper rejection helper
    $tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("nv-tdp-selftest-" + [Guid]::NewGuid().ToString('N'))
    try {
        New-Item -ItemType Directory -Force -Path $tempRoot | Out-Null
        $probeFile = Join-Path $tempRoot 'probe.txt'
        Write-Utf8LfFile -Path $probeFile -Content "selftest-payload"
        $goodHash = Get-Sha256Hex -Path $probeFile
        Test-Sha256Strict -FilePath $probeFile -ExpectedHash $goodHash -Label 'probe' | Out-Null

        $rejected = $false
        try {
            Test-Sha256Strict -FilePath $probeFile -ExpectedHash ('0' * 64) -Label 'probe' | Out-Null
        } catch {
            $rejected = $true
        }
        if (-not $rejected) {
            throw "Tampered SHA-256 was not rejected by Test-Sha256Strict!"
        }
        Write-Step "SHA-256 verifier pass + tamper rejection PASSED."

        # 4. Isolated temp-dir install (-SkipDownload) + launcher verification + uninstall
        $sandboxInstall = Join-Path $tempRoot 'install-sandbox'
        Invoke-Install -TargetDir $sandboxInstall -NoDownload
        foreach ($expectedFile in @(
            'nv_tdp_unlocker.py',
            'nv_unlock_suite.py',
            'upstream_releases.json',
            'START-NV-UNLOCK-SUITE.bat',
            'Inspect-GPU-Power.bat',
            'Run-TDP-Wizard.bat',
            'Uninstall-Restore-Stock.bat'
        )) {
            $full = Join-Path $sandboxInstall $expectedFile
            if (-not (Test-Path -LiteralPath $full)) {
                throw "SelfTest install missing expected artifact: $expectedFile"
            }
        }
        Invoke-Uninstall -TargetDir $sandboxInstall
        if (Test-Path -LiteralPath $sandboxInstall) {
            throw "SelfTest uninstall failed to remove $sandboxInstall"
        }
        Write-Step "Isolated sandbox install + launcher check + uninstall PASSED."
    } finally {
        if (Test-Path -LiteralPath $tempRoot) {
            Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    }

    Write-Host "[PASS] install.ps1 -SelfTest completed cleanly with zero system modifications." -ForegroundColor Green
}

if ($SelfTest) {
    Invoke-SelfTest
    exit 0
}

if ($Uninstall) {
    Invoke-Uninstall -TargetDir $InstallDir -IsDryRun:$DryRun
    exit 0
}

Invoke-Install -TargetDir $InstallDir -IsDryRun:$DryRun -NoDownload:$SkipDownload -WithUefi:$IncludeUefiTools
exit 0
