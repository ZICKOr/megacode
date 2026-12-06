<#
.SYNOPSIS
    Builds the MegaCode Desktop GUI (React + Vite frontend embedded into `megacode`).
.DESCRIPTION
    1. Runs `npm run build` inside `src/cli/gui/ui` so `build.rs` embeds `ui/dist` into `megacode`.
    2. Configures MSVC build environment on Windows if `rc.exe` is not already in PATH.
    3. Builds the single `megacode` binary (`cargo build --bin megacode`).
    4. Optionally launches `megacode --gui` when `-Launch` is specified.
#>
[CmdletBinding()]
param(
    [switch]$Release,
    [switch]$Launch
)

$ErrorActionPreference = 'Stop'
$repoRoot = Resolve-Path (Join-Path $PSScriptRoot '..')
Set-Location $repoRoot

Write-Host "[1/3] Building frontend UI (src/cli/gui/ui)..." -ForegroundColor Yellow
$uiDir = Join-Path $repoRoot 'src\cli\gui\ui'
Push-Location $uiDir
try {
    if (-not (Test-Path 'node_modules')) {
        if (Test-Path 'package-lock.json') {
            npm ci
            if ($LASTEXITCODE -ne 0) {
                throw "npm ci failed with exit code $LASTEXITCODE"
            }
        }
        else {
            npm install
            if ($LASTEXITCODE -ne 0) {
                throw "npm install failed with exit code $LASTEXITCODE"
            }
        }
    }
    npm run build
    if ($LASTEXITCODE -ne 0) {
        throw "Frontend build failed with exit code $LASTEXITCODE"
    }
}
finally {
    Pop-Location
}

Write-Host "[2/3] Configuring MSVC and Cargo environment..." -ForegroundColor Yellow
if (-not (Get-Command rc.exe -ErrorAction SilentlyContinue)) {
    $vsRoots = @(
        "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools",
        "${env:ProgramFiles}\Microsoft Visual Studio\2022\Community",
        "${env:ProgramFiles}\Microsoft Visual Studio\2022\Professional",
        "${env:ProgramFiles}\Microsoft Visual Studio\2022\Enterprise",
        "${env:ProgramFiles}\Microsoft Visual Studio\18\Community"
    )
    foreach ($root in $vsRoots) {
        $vcBat = Join-Path $root 'VC\Auxiliary\Build\vcvars64.bat'
        if (Test-Path $vcBat) {
            cmd /c "`"$vcBat`" >nul 2>&1 && set" | ForEach-Object {
                if ($_ -match '^([^=]+)=(.*)$') {
                    [Environment]::SetEnvironmentVariable($matches[1], $matches[2], 'Process')
                }
            }
            break
        }
    }
}

if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path ([System.IO.Path]::GetTempPath()) 'megacode-target'
}

$profile = if ($Release) { 'release' } else { 'debug' }
Write-Host "[3/3] Building megacode ($profile)..." -ForegroundColor Yellow
$cargoArgs = @('build', '--bin', 'megacode')
if ($Release) {
    $cargoArgs += '--release'
}
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

$builtExe = Join-Path $env:CARGO_TARGET_DIR "$profile\megacode.exe"
if (-not (Test-Path $builtExe)) {
    throw "Expected binary not found at: $builtExe"
}

$releaseDir = Join-Path $repoRoot 'release'
New-Item -ItemType Directory -Path $releaseDir -Force | Out-Null

# Stop any running MegaCode server/app process inside release\ or installed AppData channels
$stopPrefixes = @(
    ([System.IO.Path]::GetFullPath($releaseDir)).TrimEnd('\') + '\',
    (Join-Path $env:LOCALAPPDATA 'megacode\builds\'),
    (Join-Path $env:LOCALAPPDATA 'Programs\megacode\')
)
Get-Process -ErrorAction SilentlyContinue | Where-Object {
    try {
        $procPath = $_.Path
        $procPath -and ($stopPrefixes | Where-Object { $procPath.StartsWith($_, [System.StringComparison]::OrdinalIgnoreCase) } | Select-Object -First 1)
    } catch { $false }
} | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

# Remove legacy stale binaries/assets from earlier prototype layouts
foreach ($stale in @('AlphaCode-Desktop.exe', 'alphacode-desktop.exe', 'AlphaCode.exe', 'AlphaCode.Legacy.exe')) {
    $stalePath = Join-Path $releaseDir $stale
    if (Test-Path $stalePath) {
        Remove-Item -Force $stalePath
    }
}
$staleUi = Join-Path $releaseDir 'ui'
if (Test-Path $staleUi) {
    Remove-Item -Recurse -Force $staleUi
}

$stagedExe = Join-Path $releaseDir 'megacode.exe'
Copy-Item $builtExe $stagedExe -Force

$hostName = 'MegaCode.Desktop.exe'
$builtHost = Join-Path $env:CARGO_TARGET_DIR "$profile\$hostName"
if (-not (Test-Path -LiteralPath $builtHost -PathType Leaf)) { throw "Missing desktop launcher $builtHost" }
Copy-Item -LiteralPath $builtHost -Destination (Join-Path $releaseDir $hostName) -Force

Write-Host "Build complete: $stagedExe" -ForegroundColor Green
if ($Launch) {
    Write-Host "Launching MegaCode GUI..." -ForegroundColor Cyan
    & $stagedExe --gui
}
