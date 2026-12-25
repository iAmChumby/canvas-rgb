<#
.SYNOPSIS
  Removes canvas-rgb with ONE UAC prompt. Run it unelevated.
.DESCRIPTION
  The elevated child (uninstall-elevated.ps1) first stops the service (its shutdown hands the fans
  back to BIOS), then runs canvas-rgb-svc.exe --restore-bios as the check (every fan header on BIOS;
  a PC with no fan driver carries on when bios-state.json lists no header), then deletes the service,
  removes the install dir and restores SignalRgbService from its record. It refuses an -InstallDir
  that is not a canvas-rgb install. Back unelevated: removes the Run entries and the PATH entry,
  restores SignalRGB's autostart from its record. %APPDATA%\canvas-rgb and the two %LOCALAPPDATA%
  canvas-rgb folders are kept unless -PurgeConfig.
  -WhatIf prints the plan and changes nothing: no prompt, no elevation.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [switch]$PurgeConfig,
    [string]$InstallDir = (Join-Path $env:ProgramFiles 'canvas-rgb')
)

$ErrorActionPreference = 'Stop'
$dry = [bool]$WhatIfPreference
. (Join-Path $PSScriptRoot 'lib.ps1')
try { $InstallDir = Trim-InstallDir $InstallDir } catch { Write-Host $_.Exception.Message; exit 1 }
$c = Get-CanvasConst
$programData = Join-Path $env:ProgramData $c.AppName
$appData = Join-Path $env:APPDATA $c.AppName
$localDataDirs = @(Get-UserLocalDataDirs)
# Refuse a folder that is not a canvas-rgb install before the plan prints and before any prompt.
try {
    Assert-InstallDirSafe -Path $InstallDir
    if ($PurgeConfig) {
        Assert-UserHomeSafe -Path $appData
        foreach ($d in $localDataDirs) { Assert-UserHomeSafe -Path $d }
    }
} catch {
    Write-Host $_.Exception.Message
    exit 1
}
$machineRestorePath = Join-Path $programData $c.RestoreFile
$userRestorePath = Join-Path $appData $c.RestoreFile

$machineRestore = $null
$machineRestoreError = $null
try { $machineRestore = Read-RestoreFileSafe -Path $machineRestorePath } catch { $machineRestoreError = "$machineRestorePath ($($_.Exception.Message))" }
$userRestore = $null
$userRestoreError = $null
try { $userRestore = Read-RestoreFileSafe -Path $userRestorePath } catch { $userRestoreError = "$userRestorePath ($($_.Exception.Message))" }
$serviceExists = [bool](Get-Service -Name $c.ServiceName -ErrorAction SilentlyContinue)

$plan = Get-UninstallPlan -E @{
    InstallDir = $InstallDir; ProgramDataDir = $programData; AppDataDir = $appData
    LocalAppDataDirs = $localDataDirs
    PurgeConfig = [bool]$PurgeConfig; ServiceExists = $serviceExists
    MachineRestore = $machineRestore; UserRestore = $userRestore
    MachineRestoreError = $machineRestoreError; UserRestoreError = $userRestoreError
}
$plan | ForEach-Object { Write-Host $_ }

if ($dry) {
    Write-Host ''
    Write-Host 'WhatIf: nothing was changed, stopped, removed or elevated.'
    exit 0
}

# ---- real run from here ----
function Fail([string]$Message) { Write-Host $Message; exit 1 }
if (Test-IsAdmin) { Fail 'Run uninstall.ps1 unelevated. It asks for elevation once, itself.' }

$stage = Join-Path $env:TEMP 'canvas-rgb-uninstall'
New-Item -ItemType Directory -Path $stage -Force | Out-Null
$log = Join-Path $stage 'uninstall-elevated.log'
Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue
# A state file from an earlier uninstall says nothing about this one.
Clear-UninstallState
$child = Join-Path $PSScriptRoot 'uninstall-elevated.ps1'
$childArgs = '-NoProfile -ExecutionPolicy Bypass -File "{0}" -InstallDir "{1}" -LogFile "{2}"' -f $child, $InstallDir, $log
if ($PurgeConfig) { $childArgs += ' -PurgeConfig' }
Write-Host 'Requesting elevation (the one UAC prompt)...'
# token: a new elevated administrator token (UAC). The machine-wide half only; the per-user half runs as the person.
$p = Start-Process -FilePath 'powershell.exe' -ArgumentList $childArgs -Verb RunAs -Wait -PassThru
if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Encoding UTF8 | ForEach-Object { Write-Host $_ } }
# Exit 2 = the elevated work finished except the SignalRGB machine record (unreadable, kept): carry on with the per-user steps.
# Exit 3 = the elevated work finished except the OpenRGB folder, which was kept whole because an OpenRGB still runs in it.
$elevatedPartial = ($p.ExitCode -eq 2 -or $p.ExitCode -eq 3)
if ($p.ExitCode -ne 0 -and -not $elevatedPartial) {
    # The uninstall can fail half way: the service or the files can already be gone (#64). The
    # elevated child wrote down what it removed, and that is what is said here.
    $words = Read-UninstallState
    if ($words) { Write-Host $words }
    Fail "Elevated step failed (exit $($p.ExitCode)). Per-user steps were not run."
}
Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue

# Per-user steps, unelevated (uninstall-user.ps1 is shared with the Inno uninstaller).
$userArgs = @{ InstallDir = $InstallDir }
if ($PurgeConfig) { $userArgs.PurgeConfig = $true }
& (Join-Path $PSScriptRoot 'uninstall-user.ps1') @userArgs
if (-not $?) { Fail 'The per-user step failed.' }
if ($p.ExitCode -eq 3) { Fail 'uninstall finished, except: an OpenRGB is still running, so the folder it holds was kept whole and not deleted. Close OpenRGB (or restart the PC) and remove that folder by hand. See the messages above.' }
if ($elevatedPartial) { Fail 'uninstall finished, except: the SignalRGB service start type was not restored (unreadable machine record, kept). See the messages above.' }
Write-Host ''
Write-Host 'uninstall finished.'
exit 0
