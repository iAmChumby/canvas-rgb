<#
.SYNOPSIS
  Starts canvas-rgb again after an install that did not finish (#65). Run elevated by the Inno
  installer when Setup ends without finishing, so a failed or cancelled update does not leave the
  fans on the motherboard's own settings.
  -StoppedRunningService: the first step of this run stopped a running service.
  -ElevatedStepRan: the machine-wide step ran. It starts the service itself when it fails, so it is
    not started a second time here.
  -CopyStarted: Inno's copy of the files started. Without -ElevatedStepRan the install folder may
    hold a mix of the old and the new files. The service is not started from that, now or with
    Windows: the fans stay on the motherboard's own curve, which is safe.
  -ServiceUpdate: the service ran this setup (/SERVICEUPDATE), and its start finishes the update.
  -HoldOnly: Inno is about to copy the first file. Keep the service from starting with Windows,
    so a setup that is killed here does not leave a mix to be started. Nothing else is done.
  Exit 4: left stopped, but Windows could not be told not to start it.
  Exit 0: the service runs again. Exit 1: it could not be started (it failed to start, or there is
  no such service). Exit 2: it was left stopped on
  purpose (the copy had started). Exit 3: there was nothing to start.
#>
param(
    [switch]$StoppedRunningService,
    [switch]$ElevatedStepRan,
    [switch]$CopyStarted,
    [switch]$ServiceUpdate,
    [switch]$HoldOnly,
    [string]$LogFile = ''
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
function Say([string]$t) { Write-Step $t $LogFile }

try {
    if (-not (Test-IsAdmin)) { throw 'restart-canvas.ps1 must run elevated.' }
    $held = @{}
    if ($HoldOnly) {
        Set-CanvasRgbServiceHold -Hold $true -Result $held | ForEach-Object { Say $_ }
        exit $(if ($held.Failed) { 4 } else { 0 })
    }
    # The copy finished and the machine-wide step ran: the set is whole, even when that step was
    # ended before it could say so.
    if ($CopyStarted -and $ElevatedStepRan) { Set-CanvasRgbServiceHold -Hold $false | ForEach-Object { Say $_ } }
    $decision = Get-InstallRestartDecision -StoppedRunningService ([bool]$StoppedRunningService) `
        -ElevatedStepRan ([bool]$ElevatedStepRan) -CopyStarted ([bool]$CopyStarted) -ServiceUpdate ([bool]$ServiceUpdate)
    switch ($decision) {
        'not-stopped' {
            Say '  this run did not stop canvas-rgb, so there is nothing to start again'
            exit 3
        }
        'already-handled' {
            Say '  the machine-wide step starts canvas-rgb itself, so it is not started a second time'
            exit 3
        }
        'leave-stopped' {
            if (-not (Get-Service -Name (Get-CanvasConst).ServiceName -ErrorAction SilentlyContinue)) {
                # A first install that ended in the middle of the copy: no old files, nothing stopped.
                Say '  canvas-rgb is not installed as a service on this PC, so there is nothing to start again'
                exit 3
            }
            Set-CanvasRgbServiceHold -Hold $true -Result $held | ForEach-Object { Say $_ }
            if ($held.Failed) {
                Say '  canvas-rgb is not started again, but Windows may still start it at the next restart, from a mix of the old and the new files. Run setup again before you restart your PC.'
                exit 4
            }
            Say '  canvas-rgb is not started again: the install folder may hold a mix of the old and the new files, so it could run the wrong program. Your fans stay on your motherboard''s own settings. Run setup again.'
            exit 2
        }
    }
    $r = @{}
    Start-CanvasRgbService -WasRunning $true -Result $r | ForEach-Object { Say $_ }
    if ($r.Missing) {
        # No service object: nothing was started, so "started again" would be false.
        Say '  canvas-rgb is not installed as a service on this PC, so it could not be started again: your fans stay on your motherboard''s own settings until you run setup again'
        exit 1
    }
    if ($r.Failed) {
        Say '  canvas-rgb could not be started again: your fans stay on your motherboard''s own settings until you run setup again'
        exit 1
    }
    Say '  canvas-rgb was started again'
    exit 0
} catch {
    Say "FAILED: $($_.Exception.Message)"
    exit 1
}
