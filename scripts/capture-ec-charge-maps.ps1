<#
.SYNOPSIS
    Guided read-only EC charge-control reconnaissance capture for MiniBook X U300.

.DESCRIPTION
    Runs the bounded ec_charge_recon capture in a battery -> charging -> battery
    (A-B-A) sequence and then produces an offline diff report.

    This script intentionally performs no EC RAM writes and no power-state
    transitions. The only physical state change is the user plugging or
    unplugging the charger when prompted. Administrator rights are required
    because PawnIO is a privileged hardware-access driver.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\capture-ec-charge-maps.ps1
#>

[CmdletBinding()]
param(
    [string]$OutputDir = "target\ec-charge-recon",
    [ValidateRange(1, 8)]
    [int]$Rounds = 3,
    [ValidateRange(0, 50)]
    [int]$DelayMs = 2,
    [switch]$SkipBuild
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = Split-Path -Parent $scriptDir
$exePath = Join-Path $repoRoot "target\debug\examples\ec_charge_recon.exe"
$outputPath = Join-Path $repoRoot $OutputDir

function Require-Administrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "Run this script as Administrator: PawnIO/EC access is privileged."
    }
}

function Build-Probe {
    if ($SkipBuild) {
        return
    }
    $shim = Join-Path $repoRoot "target\tools\rcpp-shim"
    $binutils = Join-Path $repoRoot "target\tools\msys2-binutils\extracted\mingw64\bin"
    $cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    $env:PATH = "$shim;$binutils;$cargoBin;$env:PATH"

    Write-Host "Building read-only probe: cargo build --example ec_charge_recon --jobs 2" -ForegroundColor DarkGray
    & cargo "+stable-x86_64-pc-windows-gnu" build --example ec_charge_recon --jobs 2
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }
}

function Show-BatteryFact {
    try {
        $battery = Get-CimInstance Win32_Battery -ErrorAction Stop | Select-Object -First 1
        if ($null -ne $battery) {
            # Win32_Battery.BatteryStatus: 1 means discharging; 2 means on AC.
            # It is only a coarse prompt aid; the authoritative context is
            # recorded inside each JSON capture by the probe itself.
            Write-Host ("  Windows battery fact: charge={0}% status={1}" -f $battery.EstimatedChargeRemaining, $battery.BatteryStatus) -ForegroundColor DarkGray
        }
    } catch {
        Write-Host "  Windows battery fact unavailable; continuing because probe records its own context." -ForegroundColor DarkYellow
    }
}

function Wait-ForPhysicalState {
    param(
        [Parameter(Mandatory = $true)][string]$Instruction,
        [Parameter(Mandatory = $true)][int]$SettleSeconds
    )
    Write-Host ""
    Write-Host $Instruction -ForegroundColor Cyan
    Show-BatteryFact
    [void](Read-Host "Press Enter after the physical state is set")
    if ($SettleSeconds -gt 0) {
        Write-Host "  Waiting $SettleSeconds seconds for EC/charging logic to settle..." -ForegroundColor DarkGray
        Start-Sleep -Seconds $SettleSeconds
    }
}

function Invoke-Capture {
    param(
        [Parameter(Mandatory = $true)][string]$Label,
        [Parameter(Mandatory = $true)][string]$File
    )
    Write-Host "  Reading 256 EC bytes, rounds=$Rounds delay=${DelayMs}ms -> $File" -ForegroundColor DarkGray
    & $exePath capture --label $Label --output $File --rounds $Rounds --delay-ms $DelayMs
    if ($LASTEXITCODE -ne 0) {
        throw "capture '$Label' failed with exit code $LASTEXITCODE; refusing to continue with partial evidence"
    }
}

try {
    Require-Administrator
    Build-Probe
    if (-not (Test-Path $exePath)) {
        throw "probe executable not found: $exePath"
    }
    New-Item -ItemType Directory -Force -Path $outputPath | Out-Null

    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $runDir = Join-Path $outputPath $stamp
    New-Item -ItemType Directory -Force -Path $runDir | Out-Null

    Write-Host ""
    Write-Host "READ-ONLY EC CHARGE-CONTROL RECON" -ForegroundColor Green
    Write-Host "This script does not write EC RAM and does not change power state programmatically. Physically plugging/unplugging the charger is the only stimulus."
    Write-Host "The production minibook-toolkit-hw service may keep running: the probe uses the cooperative Global\Access_EC mutex."
    Write-Host "Output directory: $runDir"

    $batteryBefore = Join-Path $runDir "battery-before.json"
    $charging = Join-Path $runDir "charging.json"
    $batteryAfter = Join-Path $runDir "battery-after.json"
    $report = Join-Path $runDir "diff-report.md"

    Wait-ForPhysicalState "STEP 1/3: unplug the charger and run on battery." 20
    Invoke-Capture "battery-before" $batteryBefore

    Wait-ForPhysicalState "STEP 2/3: plug in the charger. Wait until charging has actually started; do not press Enter instantly." 35
    Invoke-Capture "charging" $charging

    Wait-ForPhysicalState "STEP 3/3: unplug the charger again and return to battery power." 20
    Invoke-Capture "battery-after" $batteryAfter

    Write-Host ""
    Write-Host "Building offline diff report..." -ForegroundColor DarkGray
    & $exePath diff --output $report $batteryBefore $charging $batteryAfter
    if ($LASTEXITCODE -ne 0) {
        throw "diff failed with exit code $LASTEXITCODE"
    }

    Write-Host ""
    Write-Host "Done. Evidence files:" -ForegroundColor Green
    Write-Host "  $batteryBefore"
    Write-Host "  $charging"
    Write-Host "  $batteryAfter"
    Write-Host "  $report"
    Write-Host ""
    Write-Host "IMPORTANT: a changed byte is only an observational candidate, not proof of a charge-control register. No EC writes are permitted in this phase." -ForegroundColor Yellow
    Write-Host "PRIVACY: raw JSON captures can contain battery/firmware identity bytes. Keep them local; do not commit or upload them casually." -ForegroundColor Yellow
    exit 0
} catch {
    Write-Host ""
    Write-Host "ERROR: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
