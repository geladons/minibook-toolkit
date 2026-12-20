#Requires -Version 5.1
<#
.SYNOPSIS
    Prepares the MinGW binutils required to build power-mode with the
    stable-x86_64-pc-windows-gnu toolchain on a machine without Visual Studio.

.DESCRIPTION
    The rustup self-contained MinGW directory ships dlltool.exe/ld.exe/gcc but
    no as.exe. dlltool invokes the assembler at runtime when generating the
    windows_x86_64_gnu import libraries, so the link step fails on a fresh
    machine. This script downloads the MSYS2 mingw-w64-x86_64-binutils package
    plus its runtime DLL dependencies directly from the canonical MSYS2
    repository (no MSYS2 installation required) and extracts them into
    target\tools\msys2-binutils\, which is gitignored.

    Extraction uses the bsdtar.exe that ships with Windows 11
    (C:\Windows\System32\tar.exe), which reads zstd-compressed pacman
    packages natively.

    Package files already present in the cache directory are not downloaded
    again, so the script can be re-run cheaply or pre-seeded offline.

    After running it, prepend this directory to PATH for build shells:

        target\tools\msys2-binutils\extracted\mingw64\bin

    Exact package versions below are the ones validated on the development
    machine (2026-12-19). If one of them is no longer hosted (the rolling
    MSYS2 repository eventually drops superseded versions), look up the
    current file names at https://repo.msys2.org/mingw/mingw64/ and update
    the $Packages list; any recent binutils 2.x works.

.PARAMETER ToolsDir
    Override the installation root (default: target\tools\msys2-binutils
    inside the repository). Used mainly for testing.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
#>
param(
    [string]$ToolsDir = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\tools\msys2-binutils')
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest is much faster without the progress bar

$RepoBase = 'https://repo.msys2.org/mingw/mingw64'
$Packages = @(
    'mingw-w64-x86_64-binutils-2.45-1-any.pkg.tar.zst',
    'mingw-w64-x86_64-gettext-runtime-1.0-1-any.pkg.tar.zst',
    'mingw-w64-x86_64-libiconv-1.19-1-any.pkg.tar.zst',
    'mingw-w64-x86_64-libwinpthread-git-12.0.0.r747.g1a99f8514-1-any.pkg.tar.zst',
    'mingw-w64-x86_64-zlib-1.4-3-any.pkg.tar.zst',
    'mingw-w64-x86_64-zstd-1.6.0-1-any.pkg.tar.zst'
)

$CacheDir = Join-Path $ToolsDir 'pkg-cache'
$ExtractDir = Join-Path $ToolsDir 'extracted'
$TarExe = Join-Path $env:SystemRoot 'System32\tar.exe'

if (-not (Test-Path $TarExe)) {
    throw "Windows bsdtar not found at $TarExe; cannot extract .pkg.tar.zst packages."
}

New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null
New-Item -ItemType Directory -Force -Path $ExtractDir | Out-Null

foreach ($pkg in $Packages) {
    $dest = Join-Path $CacheDir $pkg
    if (Test-Path $dest) {
        Write-Output "cached: $pkg"
    } else {
        $url = "$RepoBase/$pkg"
        Write-Output "downloading: $url"
        Invoke-WebRequest -Uri $url -OutFile $dest -UseBasicParsing
    }
}

foreach ($pkg in $Packages) {
    $file = Join-Path $CacheDir $pkg
    Write-Output "extracting: $pkg"
    & $TarExe -xf $file -C $ExtractDir
    if ($LASTEXITCODE -ne 0) { throw "tar failed for $pkg (exit $LASTEXITCODE)" }
}

$BinDir = Join-Path $ExtractDir 'mingw64\bin'
$Assembler = Join-Path $BinDir 'as.exe'
if (-not (Test-Path $Assembler)) {
    throw "as.exe missing after extraction; package layout unexpected."
}

Write-Output ''
Write-Output "binutils ready: $BinDir"
Write-Output 'prepend it to PATH for build shells, e.g.:'
Write-Output ('  $env:PATH = ''{0};'' + $env:PATH' -f $BinDir)
Write-Output 'then run: cargo build --release'
