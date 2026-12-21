<#
.SYNOPSIS
    Builds the release binary for SpottyPlaylist and compiles the Inno Setup Windows installer.

.DESCRIPTION
    1. Reads [package].version from Cargo.toml.
    2. Runs `cargo build --release` (unless -SkipBuild is passed).
    3. Compiles `installer/SpottyPlaylist.iss` via ISCC.exe into `dist/SpottyPlaylist-Setup-<version>.exe`.
    4. Generates and prints a SHA-256 checksum file alongside the installer.

.EXAMPLE
    .\scripts\build-installer.ps1
    .\scripts\build-installer.ps1 -SkipBuild
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [string]$VersionOverride = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot
try {
    # 1. Extract version from Cargo.toml (or use -VersionOverride for CI beta tags)
    if ($VersionOverride -ne "") {
        $Version = $VersionOverride.Trim().TrimStart('v', 'V')
    } else {
        $cargoToml = Get-Content -Path "Cargo.toml" -Raw
        if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
            throw "Could not determine [package].version from Cargo.toml"
        }
        $Version = $Matches[1]
    }
    # Windows PE VersionInfoVersion requires numeric A.B.C.D (strip any -beta.N suffix).
    $coreVersion = ($Version -split '[-+]')[0]
    $coreParts = $coreVersion -split '\.'
    $vMaj = if ($coreParts.Length -ge 1) { [int]$coreParts[0] } else { 0 }
    $vMin = if ($coreParts.Length -ge 2) { [int]$coreParts[1] } else { 0 }
    $vPat = if ($coreParts.Length -ge 3) { [int]$coreParts[2] } else { 0 }
    $vBld = 0
    if ($Version -match '-beta\.(\d+)') {
        $vBld = [int]$Matches[1]
    }
    $NumericVersion = "$vMaj.$vMin.$vPat.$vBld"
    Write-Host "==> SpottyPlaylist version: $Version (PE: $NumericVersion)" -ForegroundColor Cyan

    # 2. Build standalone release binary
    if (-not $SkipBuild) {
        Write-Host "==> Building release binary (cargo build --release)..." -ForegroundColor Cyan
        cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    }

    $ReleaseExe = Join-Path $RepoRoot "target\release\SpottyPlaylist.exe"
    if (-not (Test-Path $ReleaseExe)) {
        throw "Release binary not found at $ReleaseExe. Run without -SkipBuild first."
    }

    # 3. Locate Inno Setup Compiler (ISCC.exe)
    $IsccPath = $null
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) {
        $IsccPath = $cmd.Source
    } else {
        $candidates = @(
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe",
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        )
        foreach ($candidate in $candidates) {
            if (Test-Path $candidate) {
                $IsccPath = $candidate
                break
            }
        }
    }

    if (-not $IsccPath) {
        throw "Inno Setup 6 compiler (ISCC.exe) not found. Install via: winget install JRSoftware.InnoSetup"
    }
    Write-Host "==> Using ISCC: $IsccPath" -ForegroundColor Cyan

    # 4. Ensure output directory exists and compile installer
    $DistDir = Join-Path $RepoRoot "dist"
    if (-not (Test-Path $DistDir)) {
        New-Item -ItemType Directory -Path $DistDir | Out-Null
    }

    $IssPath = Join-Path $RepoRoot "installer\SpottyPlaylist.iss"
    Write-Host "==> Compiling installer..." -ForegroundColor Cyan
    & $IsccPath "/DMyAppVersion=$Version" "/DMyAppNumericVersion=$NumericVersion" $IssPath
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC failed with exit code $LASTEXITCODE"
    }

    $SetupExe = Join-Path $DistDir "SpottyPlaylist-Setup-$Version.exe"
    if (-not (Test-Path $SetupExe)) {
        throw "Expected installer output not found at $SetupExe"
    }

    # 5. Compute and save SHA-256 checksum
    $HashInfo = Get-FileHash -Path $SetupExe -Algorithm SHA256
    $ChecksumLine = "$($HashInfo.Hash.ToLowerInvariant())  $(Split-Path -Leaf $SetupExe)"
    $ChecksumFile = "$SetupExe.sha256"
    Set-Content -Path $ChecksumFile -Value $ChecksumLine -Encoding ASCII

    $SizeBytes = (Get-Item $SetupExe).Length
    $SizeMB = [math]::Round($SizeBytes / 1MB, 2)

    Write-Host ""
    Write-Host "==> Installer built successfully!" -ForegroundColor Green
    Write-Host "    Installer : $SetupExe ($SizeMB MB / $SizeBytes bytes)"
    Write-Host "    SHA-256   : $($HashInfo.Hash.ToLowerInvariant())"
    Write-Host "    Checksum  : $ChecksumFile"
    Write-Host ""
    Write-Host "Verify on another Windows PC with:" -ForegroundColor DarkGray
    Write-Host "    Get-FileHash -Algorithm SHA256 '$((Split-Path -Leaf $SetupExe))'" -ForegroundColor DarkGray
}
finally {
    Pop-Location
}
