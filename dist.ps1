#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Builds a self-contained, versioned, portable release zip of KeyCast.

.DESCRIPTION
    Compiles a release build (icon + version info + manifest are embedded by
    build.rs, the VCRuntime is statically linked), stages the .exe alongside the
    docs and a `keycast.portable` marker (so config + telemetry live next to the
    .exe), zips it as keycast-<version>-windows-x64.zip, and writes a SHA-256
    checksum next to it. Run from the repository root.

.PARAMETER NoBuild
    Skip `cargo build --release` and package the existing target\release\keycast.exe.

.PARAMETER Installer
    Also build the Inno Setup installer (keycast-<version>-setup.exe) if the Inno
    Setup compiler (iscc) is available.

.EXAMPLE
    pwsh -File dist.ps1
.EXAMPLE
    pwsh -File dist.ps1 -Installer
#>
[CmdletBinding()]
param(
    [switch]$NoBuild,
    [switch]$Installer
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path 'Cargo.toml')) {
    throw 'Run dist.ps1 from the repository root (Cargo.toml not found here).'
}

# --- Version from Cargo.toml ([package] version) ---
$cargo = Get-Content -Raw -Path 'Cargo.toml'
if ($cargo -notmatch '(?ms)^\[package\].*?^\s*version\s*=\s*"([^"]+)"') {
    throw 'Could not parse the package version from Cargo.toml.'
}
$version = $Matches[1]
$name    = "keycast-$version-windows-x64"
Write-Host "KeyCast dist -> $name" -ForegroundColor Cyan

# --- Build ---
if (-not $NoBuild) {
    Write-Host 'Building release (cargo build --release)...' -ForegroundColor DarkGray
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed (exit $LASTEXITCODE)." }
}
$exe = 'target\release\keycast.exe'
if (-not (Test-Path $exe)) { throw "$exe not found. Run without -NoBuild to build it first." }

# --- Stage ---
$distRoot = 'target\dist'
$stage    = Join-Path $distRoot $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Copy-Item $exe (Join-Path $stage 'keycast.exe')
foreach ($doc in 'README.md', 'PRIVACY.md', 'LICENSE', 'CHANGELOG.md') {
    if (Test-Path $doc) { Copy-Item $doc (Join-Path $stage $doc) }
    else { Write-Warning "$doc not found - omitted from the package." }
}

# Portable by default: an empty marker so config.toml + telemetry.jsonl live beside
# the .exe. Delete it after extracting to use %APPDATA%\KeyCast instead.
New-Item -ItemType File -Path (Join-Path $stage 'keycast.portable') | Out-Null

# --- Zip (top-level folder = $name) ---
$zip = Join-Path $distRoot "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal

# --- SHA-256 (sha256sum-compatible: "<hash>  <file>") ---
$hash    = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLower()
$sumFile = "$zip.sha256"
"$hash  $name.zip" | Set-Content -Path $sumFile -Encoding ascii

# --- Optional installer (Inno Setup) ---
$setup = $null
if ($Installer) {
    $iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
    if (-not $iscc) {
        foreach ($guess in @(
                "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
                "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
                "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
            )) {
            if (Test-Path $guess) { $iscc = $guess; break }
        }
    }
    if (-not $iscc) {
        Write-Warning "Inno Setup (iscc) not found - skipping installer. Install it with 'choco install innosetup' or put iscc on PATH."
    }
    else {
        Write-Host 'Building installer (Inno Setup)...' -ForegroundColor DarkGray
        & $iscc "/DMyAppVersion=$version" 'installer\keycast.iss'
        if ($LASTEXITCODE -ne 0) { throw "iscc failed (exit $LASTEXITCODE)." }
        $setup = Join-Path $distRoot "keycast-$version-setup.exe"
        if (Test-Path $setup) {
            $setupHash = (Get-FileHash -Algorithm SHA256 -Path $setup).Hash.ToLower()
            "$setupHash  keycast-$version-setup.exe" | Set-Content -Path "$setup.sha256" -Encoding ascii
        }
    }
}

# --- Report ---
$sizeMB = '{0:N2}' -f ((Get-Item $zip).Length / 1MB)
Write-Host ''
Write-Host 'Done.' -ForegroundColor Green
Write-Host "  zip    : $zip  ($sizeMB MB)"
Write-Host "  sha256 : $hash"
Write-Host "  sums   : $sumFile"
if ($setup -and (Test-Path $setup)) {
    $setupMB = '{0:N2}' -f ((Get-Item $setup).Length / 1MB)
    Write-Host "  setup  : $setup  ($setupMB MB)"
    Write-Host "  sha256 : $setupHash"
}
