<#
.SYNOPSIS
  The per-user half of a canvas-rgb install: API token, HKCU Run entry (tray only), SignalRGB autostart removal
  (when Y), user PATH. Run it as the LOGGED-IN user, never elevated for another account.
.DESCRIPTION
  setup.ps1 runs this after its elevated child. The Inno Setup installer (which itself runs elevated)
  runs it through ExecAsOriginalUser, so HKCU and %APPDATA% are the user who started the installer.
  Safe to run again: the token is kept, the Run values are overwritten, the SignalRGB record keeps its
  earlier entries.
#>
param(
    [Parameter(Mandatory)][string]$InstallDir,
    [ValidateSet('Y', 'N')][string]$SignalRgb = 'N'
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
$c = Get-CanvasConst
$appData = Join-Path $env:APPDATA $c.AppName

$sgSvc = Get-SignalRgbServiceInfo
$found = Find-SignalRgbAutostart -RunValues (Get-RunValueTable) -StartupFiles (Get-UserStartupFiles) `
    -ServiceStartType $(if ($sgSvc) { $sgSvc.StartType } else { '' }) -ServiceName $(if ($sgSvc) { $sgSvc.Name } else { '' })

$token = Join-Path $appData $c.TokenFile
if (Initialize-ApiToken -Path $token) { Write-Host "token: created $token" } else { Write-Host "token: $token exists, left as is" }

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
# Only the fan service starts the daemon (in the user's session, with no window). Older installs wrote a
# Run value that started it from Explorer with a console (#6): delete it on every install and update.
if (Get-ItemProperty -LiteralPath $runKey -Name $c.RunKeyDaemon -ErrorAction SilentlyContinue) {
    Remove-ItemProperty -LiteralPath $runKey -Name $c.RunKeyDaemon
    Write-Host "HKCU Run: removed the stale $($c.RunKeyDaemon) value (the service starts the daemon)"
}
Set-ItemProperty -LiteralPath $runKey -Name $c.RunKeyTray -Value ('"{0}"' -f (Join-Path $InstallDir $c.TrayExe))
Write-Host "HKCU Run: set $($c.RunKeyTray)"

$signalRgbStaysOn = $false
if ($SignalRgb -eq 'Y') {
    foreach ($f in $found.LeftFiles) { Write-Host "Startup: left $f in place. If it starts SignalRGB with Windows, delete it yourself." }
    $restore = Join-Path $appData $c.RestoreFile
    $backupDir = Join-Path $appData 'signalrgb-startup-backup'
    # An earlier install may have left a record. Its entries stay in it, what SignalRGB has added since goes in
    # beside them, and only then is anything turned off: uninstall can put back only what the record holds.
    $earlier = $null
    $unreadable = $null
    try {
        $earlier = Read-RestoreFileSafe -Path $restore
        if (-not $earlier -and (Test-Path -LiteralPath $restore)) { $unreadable = 'it is empty' }
    } catch { $unreadable = $_.Exception.Message }
    if ($unreadable) {
        Write-Host "restore record unreadable: $restore ($unreadable). It was kept as it is, and SignalRGB still starts with Windows."
        $signalRgbStaysOn = $true
    } else {
        $oldRuns = @(if ($earlier) { @($earlier.runValues) | Where-Object { $_ -and $_.name } })
        $oldFiles = @(if ($earlier) { @($earlier.startupShortcuts) | Where-Object { $_ -and $_.originalPath } })
        $move = @()
        foreach ($f in $found.StartupFiles) {
            $dest = Join-Path $backupDir (Split-Path -Leaf $f)
            if ((Test-Path -LiteralPath $dest) -and -not @($oldFiles | Where-Object { $_.originalPath -ieq $f }).Count) {
                Write-Host "Startup: left $f in place (a backup with the same name, not in the record, already exists in $backupDir)"
                continue
            }
            $move += [pscustomobject]@{ name = (Split-Path -Leaf $f); originalPath = $f; backupPath = $dest }
        }
        $data = [ordered]@{
            version = 1; recordedAt = $(if ($earlier) { [string]$earlier.recordedAt } else { (Get-Date).ToString('o') })
            runValues = @(@($oldRuns | Where-Object { $_.name -notin @($found.RunValues | ForEach-Object { $_.name }) }) + @($found.RunValues))
            startupShortcuts = @(@($oldFiles | Where-Object { $_.originalPath -notin @($move | ForEach-Object { $_.originalPath }) }) + @($move))
        }
        # Written beside the record and then swapped in, so a crash never leaves half of the only way back.
        Write-RestoreFile -Path "$restore.new" -Data $data | Out-Null
        if ($earlier) { [System.IO.File]::Replace("$restore.new", $restore, [NullString]::Value) } else { [System.IO.File]::Move("$restore.new", $restore) }
        Write-Host "recorded SignalRGB autostart in $restore"
        foreach ($r in $found.RunValues) {
            Remove-ItemProperty -LiteralPath $runKey -Name $r.name
            Write-Host "HKCU Run: removed SignalRGB value $($r.name)"
        }
        foreach ($m in $move) {
            if (-not (Test-Path -LiteralPath $backupDir)) { New-Item -ItemType Directory -Path $backupDir -Force | Out-Null }
            Move-Item -LiteralPath $m.originalPath -Destination $m.backupPath -Force
            Write-Host "Startup: moved $($m.originalPath) aside to $($m.backupPath)"
        }
    }
}

$bin = Join-Path $InstallDir 'bin'
if (Set-UserPathEntry -Entry $bin) { Write-Host "PATH: added $bin to the user PATH (open a new terminal)" } else { Write-Host "PATH: $bin already on the user PATH" }
# 3: everything above is done, except that SignalRGB still starts with Windows.
if ($signalRgbStaysOn) { exit 3 }
exit 0
