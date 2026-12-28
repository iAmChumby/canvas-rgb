$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# The OpenRGB tree an update puts in place (#60). Temp folders, a fake process and a zip made here:
# no install folder, no service, no OpenRGB of the owner's own.
$dir = New-TestDir
$script:fakes = @()
# What the last test stopped, so a test can see that the update stopped nothing.
$script:stopped = @()

function New-OpenRgbTree([string]$Root, [string]$Marker) {
    New-Item -ItemType Directory -Path (Join-Path $Root 'platforms') -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $Root 'imageformats') -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $Root 'OpenRGB.exe'), "OpenRGB.exe $Marker")
    [System.IO.File]::WriteAllText((Join-Path $Root 'platforms\qwindows.dll'), "qwindows $Marker")
    [System.IO.File]::WriteAllText((Join-Path $Root 'imageformats\qgif.dll'), "qgif $Marker")
}

function New-OpenRgbZip([string]$SourceDir, [string]$ZipPath) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
    [System.IO.Compression.ZipFile]::CreateFromDirectory($SourceDir, $ZipPath)
    return $ZipPath
}

# A fake OpenRGB.exe in a temp folder: a copy of ping.exe under the name the real one has.
function Start-FakeOpenRgb([string]$OpenRgbDir) {
    New-Item -ItemType Directory -Path $OpenRgbDir -Force | Out-Null
    $exe = Join-Path $OpenRgbDir 'OpenRGB.exe'
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\ping.exe') -Destination $exe -Force
    $p = Start-Process -FilePath $exe -ArgumentList '-n', '60', '127.0.0.1' -WindowStyle Hidden -PassThru
    for ($i = 0; $i -lt 50; $i++) {
        if (Get-CimInstance Win32_Process -Filter "ProcessId = $($p.Id)" -ErrorAction SilentlyContinue) { break }
        Start-Sleep -Milliseconds 100
    }
    return $p
}

# The real list is this PC's: the owner's OpenRGB (run as SYSTEM, path unreadable without
# elevation) is on it. Every test sees only the fakes it started, so it never decides anything
# about, or stops, a process that is not its own.
$script:realProcessList = ${function:Get-OpenRgbProcessList}
function Get-OpenRgbProcessList {
    @(& $script:realProcessList | Where-Object { $script:fakes.Id -contains $_.Id })
}

# A service that looks running, with the two cmdlets the stop uses. Every stop is written down, so
# a test can see WHAT the update stopped and in which order. The real service is never touched.
function New-FakeService {
    $s = [pscustomobject]@{ Name = 'canvas-rgb-svc'; Status = 'Running' }
    $s | Add-Member -MemberType ScriptMethod -Name WaitForStatus -Value { param($Status, $Timeout) }
    return $s
}

# The uninstall runs as a temp COPY of the script with a stubbed lib.ps1: no service, no real
# install folder, no registry. -OpenRgbStub puts one OpenRGB on the list whose path cannot be
# read, which is what a reader sees when it cannot place a running process.
# -CimFailsLate lets the first list (step 0c) through and fails the one inside the OpenRGB stop,
# so the refusal that follows carries the state of the PC.
# -FakeApp puts one canvas-rgb process on the list, so the refusal can name it.
function Invoke-UninstallSandbox([string]$Name, [switch]$OpenRgbStub, [switch]$CimFails, [switch]$CimFailsLate, [switch]$FakeApp) {
    $root = Join-Path $dir $Name
    $scripts = Join-Path $root 'scripts'; $pd = Join-Path $root 'PD\canvas-rgb'; $inst = Join-Path $root 'install'
    New-Item -ItemType Directory -Path $scripts, $pd, $inst -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $inst 'canvas-rgbd.exe'), 'x')
    New-OpenRgbTree -Root (Join-Path $inst 'openrgb') -Marker 'live'
    New-OpenRgbTree -Root (Join-Path $inst 'openrgb.old') -Marker 'older'
    New-Item -ItemType Directory -Path (Join-Path $inst 'bin') -Force | Out-Null
    $src = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\uninstall-elevated.ps1') -Raw
    # GetFolderPath('CommonPrograms') returns '' once %ProgramData% points at a fake folder.
    $src = $src.Replace("[Environment]::GetFolderPath('CommonPrograms')", "'$(Join-Path $root 'StartMenu')'")
    [System.IO.File]::WriteAllText((Join-Path $scripts 'uninstall-elevated.ps1'), $src)
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $scripts
    $stubs = @'
function Test-IsAdmin { return $true }
function Assert-MachineHomeSafe { param($Path) }
function Assert-InstallDirProtected { param($Path, $Mode) }
function Get-Service { param($Name) }
function Set-Service { param($Name, [string]$StartupType) }
function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) }
function Stop-Process { param([int]$Id, [switch]$Force, [switch]$ErrorAction) }
function Remove-Item {
    param([string]$LiteralPath, [switch]$Recurse, [switch]$Force)
    if ($LiteralPath -like 'HK*') { Write-Host "STUB refused registry delete $LiteralPath"; return }
    Microsoft.PowerShell.Management\Remove-Item -LiteralPath $LiteralPath -Recurse:$Recurse -Force:$Force
}
'@
    if ($OpenRgbStub) {
        $stubs += @'
function Get-CimInstance { param($ClassName, $Filter) [pscustomobject]@{ ProcessId = 4242; ExecutablePath = '' } }
'@
    }
    if ($CimFails) {
        $stubs += @'
function Get-CimInstance { [CmdletBinding()] param($ClassName, $Filter) Write-Error 'WMI is down' }
'@
    }
    if ($CimFailsLate) {
        # The first list (step 0c) works, the one inside the OpenRGB stop does not.
        $stubs += @'
$global:CimCalls = 0
function Get-CimInstance {
    [CmdletBinding()] param($ClassName, $Filter)
    $global:CimCalls++
    if ($global:CimCalls -gt 1) { Write-Error 'WMI is down' }
    else { [pscustomobject]@{ ProcessId = 4242; ExecutablePath = '' } }
}
'@
    }
    if ($FakeApp) {
        # One canvas-rgb program is running: the uninstall stops it, and the refusal names it.
        $stubs += @'
function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) if ($Name -eq 'canvas-rgb') { [pscustomobject]@{ Id = 5150; Name = 'canvas-rgb' } } }
'@
    }
    Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value $stubs
    $log = Join-Path $root 'elevated.log'
    $cmd = '$env:ProgramData=''{0}''; & ''{1}'' -InstallDir ''{2}'' -LogFile ''{3}''; exit $LASTEXITCODE' -f (Join-Path $root 'PD'), (Join-Path $scripts 'uninstall-elevated.ps1'), $inst, $log
    $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
    return @{ Out = $out; Code = $LASTEXITCODE; Install = $inst; Log = $log }
}

# stop-canvas.ps1 runs as a temp COPY with a stubbed lib.ps1, as a child PowerShell: no real service,
# no real process. Every Stop-Service / Start-Service the script makes is printed as a CALL line.
# -ServiceStatus is what the stubbed service reports before the run; -Stuck puts an OpenRGB in the
# install folder that will not stop (the update fails after it stopped the service); without it
# the OpenRGB on the list has a path nobody can read (the update refuses at step 1).
function Invoke-StopCanvasSandbox([string]$Name, [string]$ServiceStatus, [switch]$Stuck, [switch]$MarkerBlocked, [switch]$MachineHomeUnsafe, [switch]$MarkerUnreadable, [switch]$NoOpenRgb, [switch]$StartFails, [switch]$NoService) {
    $root = Join-Path $dir $Name
    $scripts = Join-Path $root 'scripts'; $inst = Join-Path $root 'install'
    # The machine home is faked too: the note that carries "this run stopped a running service" to
    # the next step goes in there, and the real one is not ours.
    New-Item -ItemType Directory -Path $scripts, $inst, (Join-Path $root 'PD\canvas-rgb') -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\stop-canvas.ps1') -Destination $scripts
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $scripts
    $exe = if ($Stuck) { Join-Path $inst 'openrgb\OpenRGB.exe' } else { '' }
    $stubs = @"
function Test-IsAdmin { return `$true }
function Assert-MachineHomeSafe { param(`$Path) }
`$global:SvcStatus = '$ServiceStatus'
function Get-Service { param(`$Name) `$s = [pscustomobject]@{ Name = 'canvas-rgb-svc'; Status = `$global:SvcStatus }; `$s | Add-Member -MemberType ScriptMethod -Name WaitForStatus -Value { param(`$S, `$T) }; `$s }
function Stop-Service { param(`$Name, [switch]`$Force) `$global:SvcStatus = 'Stopped'; Write-Host 'CALL Stop-Service' }
function Start-Service { param(`$Name) `$global:SvcStatus = 'Running'; Write-Host 'CALL Start-Service' }
function Get-Process { [CmdletBinding()] param([string]`$Name, [int]`$Id) if (`$Id -eq 4242) { [pscustomobject]@{ Id = 4242 } } }
function Stop-Process { param([int]`$Id, [switch]`$Force, [switch]`$ErrorAction) }
function Start-Sleep { param([int]`$Milliseconds) }
function Get-CimInstance { param(`$ClassName, `$Filter) [pscustomobject]@{ ProcessId = 4242; ExecutablePath = '$exe' } }
"@
    if ($NoOpenRgb -or $MarkerBlocked) {
        # No OpenRGB runs at all: the stop has nothing to place, so it carries on and the service
        # is stopped (and the note about it is written).
        $stubs += "`r`nfunction Get-CimInstance { param(`$ClassName, `$Filter) }`r`n"
    }
    if ($StartFails) {
        # The service refuses to start again when the stop step fails (#77).
        $stubs += "`r`nfunction Start-Service { param(`$Name) Write-Host 'CALL Start-Service'; throw 'the service could not be started' }`r`n"
    }
    if ($NoService) {
        # There is no service object at all: the restart has nothing to start (#77).
        $stubs += "`r`nfunction Get-Service { param(`$Name) }`r`n"
    }
    if ($MarkerBlocked) {
        # The note cannot be written (a machine home that refuses the write).
        $stubs += "`r`nfunction Set-StoppedServiceMarker { return `$false }`r`n"
    }
    if ($MachineHomeUnsafe) {
        # The machine home is not safe: the note that carries "this run stopped a running service"
        # to the next step must not be written there (#65).
        $stubs += "`r`nfunction Assert-MachineHomeSafe { param(`$Path) throw 'STOP: the machine home is a junction or symbolic link.' }`r`n"
    }
    if ($MarkerUnreadable) {
        # The note is written but cannot be read back: the next step would not know that this run
        # stopped the service, so the update must stop (#65).
        $stubs += "`r`nfunction Test-StoppedServiceMarker { return `$false }`r`n"
    }
    Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value $stubs
    $log = Join-Path $root 'stop.log'
    # The machine home (ProgramData\canvas-rgb) is faked too: the marker that carries "this run
    # stopped a running service" to the next step goes in there, and the real one is not ours.
    $cmd = '$env:ProgramData=''{0}''; & ''{1}'' -InstallDir ''{2}'' -LogFile ''{3}''; exit $LASTEXITCODE' -f (Join-Path $root 'PD'), (Join-Path $scripts 'stop-canvas.ps1'), $inst, $log
    $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
    return @{ Out = $out; Code = $LASTEXITCODE; Marker = (Join-Path $root 'PD\canvas-rgb\stopped-service.marker'); RestartNote = (Join-Path $root 'PD\canvas-rgb\restart-failed.marker'); Log = $log }
}

# The two steps of an Inno update, one after the other, against fakes:
#   1. stop-canvas.ps1, what PrepareToInstall runs: it stops canvas-rgb before anything is copied;
#   2. setup-elevated.ps1, what runs after the files were copied: it fails at the PawnIO step.
# The first step writes the marker in the machine home ("this run stopped a running service"); the
# .iss reads it and hands the second step the switch -StoppedRunningService, because that step
# finds the service already stopped and cannot see that for itself (#60).
# -ServiceStatus is what the service reports before the run ('Running' or 'Stopped').
# Nothing real is touched: the service, the processes, the registry and the machine home are all
# fakes in a temp folder.
function Invoke-InnoUpdateSandbox([string]$Name, [string]$ServiceStatus, [switch]$HeldStartType, [switch]$OwnManual, [switch]$ScriptMode, [switch]$BadHash, [string]$MissingExe = '', [switch]$Killed) {
    $root = Join-Path $dir $Name
    $scripts = Join-Path $root 'scripts'
    $inst = Join-Path $root 'install'
    $pd = Join-Path $root 'PD'
    $machineHome = Join-Path $pd 'canvas-rgb'
    New-Item -ItemType Directory -Path $scripts, $inst, $machineHome -Force | Out-Null
    foreach ($f in 'stop-canvas.ps1', 'setup-elevated.ps1', 'lib.ps1') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot "..\$f") -Destination $scripts -Force
    }
    # The payload the Inno installer already copied into the install folder.
    foreach ($e in 'canvas-rgbd.exe', 'canvas-rgb.exe', 'canvas-rgb-svc.exe', 'canvas-rgb-cli.exe') {
        [System.IO.File]::WriteAllText((Join-Path $inst $e), 'fake')
    }
    # The OpenRGB zip the installer downloaded and verified.
    $zipSrc = Join-Path $root 'zip-src'
    New-OpenRgbTree -Root $zipSrc -Marker 'new'
    $zip = New-OpenRgbZip -SourceDir $zipSrc -ZipPath (Join-Path $root 'openrgb.zip')
    # The PawnIO installer the person picked: the sandbox refuses it, so nothing is ever run.
    $pawn = Join-Path $root 'PawnIO_setup.exe'
    [System.IO.File]::WriteAllText($pawn, 'not a real installer')
    $stubs = @"
`$global:SvcStatus = '__STATUS__'
function Test-IsAdmin { return `$true }
function Assert-MachineHomeSafe { param(`$Path) }
function Initialize-MachineHome { param(`$Path, `$LogFile) New-Item -ItemType Directory -Path `$Path -Force | Out-Null }
function Copy-InstallDirCheck { param(`$SourceDir, `$MachineHome) }
function Assert-InstallDirProtected { param(`$Path, `$Mode) }
function Get-Service { param(`$Name) `$s = [pscustomobject]@{ Name = 'canvas-rgb-svc'; Status = `$global:SvcStatus }; `$s | Add-Member -MemberType ScriptMethod -Name WaitForStatus -Value { param(`$S, `$T) }; `$s }
function Stop-Service { param(`$Name, [switch]`$Force) `$global:SvcStatus = 'Stopped'; Write-Host 'CALL Stop-Service' }
function Start-Service { param(`$Name) `$global:SvcStatus = 'Running'; Write-Host 'CALL Start-Service' }
function Get-Process { [CmdletBinding()] param([string]`$Name, [int]`$Id) }
function Stop-Process { param([int]`$Id, [switch]`$Force, [switch]`$ErrorAction) }
function Get-OpenRgbProcessList { param([string]`$State = '', [string]`$Retry = 'run setup again') @() }
function Test-OpenRgbLock { param(`$Path) @{ Ok = `$true; Sha256 = 'deadbeef' } }
function Get-FileSha256Hex { param(`$Path) 'deadbeef' }
function Test-PawnIoInstallerFile { param(`$Path) [pscustomobject]@{ Ok = `$false; Reason = 'the publisher is not the official one' } }
function Set-Service { param(`$Name, `$StartupType) Write-Host "CALL Set-Service `$StartupType"; `$global:SvcStartType = [string]`$StartupType }
function Invoke-ServiceDemandStart { param(`$Name) Write-Host 'CALL sc demand'; `$false }
"@
    $stubs += "`r`n`$global:SvcStartType = '$(if ($HeldStartType -or $OwnManual) { 'Manual' } else { 'Automatic' })'"
    $stubs = $stubs.Replace("Status = `$global:SvcStatus }", "Status = `$global:SvcStatus; StartType = `$global:SvcStartType }")
    if ($HeldStartType) { [System.IO.File]::WriteAllText((Join-Path $machineHome 'service-hold.marker'), 'held') }
    if ($BadHash) { $stubs += "`r`nfunction Get-FileSha256Hex { param(`$Path) 'not-it' }" }
    $payload = $inst
    if ($ScriptMode) {
        $payload = Join-Path $root 'payload'
        New-Item -ItemType Directory -Path $payload -Force | Out-Null
        foreach ($e in 'canvas-rgbd.exe', 'canvas-rgb.exe', 'canvas-rgb-svc.exe', 'canvas-rgb-cli.exe') { [System.IO.File]::WriteAllText((Join-Path $payload $e), 'new') }
    }
    if ($MissingExe) { Remove-Item -LiteralPath (Join-Path $payload $MissingExe) }
    # The elevated step ended where no catch runs: a power cut, or an ended process.
    if ($Killed) { $stubs += "`r`nfunction Test-OpenRgbLock { param(`$Path) exit 9 }" }
    $libText = [System.IO.File]::ReadAllText((Join-Path $scripts 'lib.ps1'))
    function Write-Lib([string]$Status) {
        [System.IO.File]::WriteAllText((Join-Path $scripts 'lib.ps1'), $libText + "`r`n" + $stubs.Replace('__STATUS__', $Status))
    }

    # Step 1: what PrepareToInstall runs. The service reports what it reports before the run.
    Write-Lib $ServiceStatus
    $log1 = Join-Path $root 'prepare.log'
    $cmd1 = '$env:ProgramData=''{0}''; & ''{1}'' -InstallDir ''{2}'' -LogFile ''{3}''; exit $LASTEXITCODE' -f $pd, (Join-Path $scripts 'stop-canvas.ps1'), $inst, $log1
    $out1 = & powershell.exe -NoProfile -Command $cmd1 2>&1 | Out-String
    $code1 = $LASTEXITCODE

    # What the .iss reads after that: the marker in the machine home.
    $marker = Join-Path $machineHome 'stopped-service.marker'
    $marked = $false
    if (Test-Path -LiteralPath $marker) {
        try { $marked = ([System.IO.File]::ReadAllText($marker) -match 'stoppedByThisRun=yes') } catch { $marked = $false }
    }

    # Step 2: the elevated step, with the switch the .iss passes when the marker says so. The
    # service is stopped by now (the first step stopped it, or it was stopped already): that is
    # the whole point, the elevated step cannot see that it was running before.
    Write-Lib 'Stopped'
    $log2 = Join-Path $root 'elevated.log'
    $sw = if ($marked) { '-StoppedRunningService' } else { '' }
    $cmd2 = '$env:ProgramData=''{0}''; & ''{1}'' -PayloadDir ''{8}'' -InstallDir ''{2}'' {7} {3} -OpenRgbZip ''{4}'' -PawnIoInstaller ''{5}'' -LogFile ''{6}''; exit $LASTEXITCODE' -f $pd, (Join-Path $scripts 'setup-elevated.ps1'), $inst, $sw, $zip, $pawn, $log2, $(if ($ScriptMode) { '' } else { '-InnoMode' }), $payload
    $out2 = & powershell.exe -NoProfile -Command $cmd2 2>&1 | Out-String
    $code2 = $LASTEXITCODE

    return @{
        Out1 = $out1; Code1 = $code1; Marked = $marked; Marker = $marker
        Out2 = $out2; Code2 = $code2
        Starts = @([regex]::Matches($out2, 'CALL Start-Service')).Count
        HoldMarker = (Test-Path -LiteralPath (Join-Path $machineHome 'service-hold.marker'))
    }
}

try {
    # ---- the stop plan: which OpenRGB may be stopped ----
    Test-Case 'the plan stops an OpenRGB that runs from the install folder' {
        $plan = @(Get-OpenRgbStopPlan -OpenRgbDir 'C:\app\openrgb' -Processes @(
            [pscustomobject]@{ Id = 11; Path = 'C:\app\openrgb\OpenRGB.exe' }
            [pscustomobject]@{ Id = 12; Path = 'C:\app\openrgb\sub\OpenRGB.exe' }
        ))
        Assert-Equal $plan.Count 2
        Assert-True (@($plan | Where-Object { $_.Stop }).Count -eq 2) 'both run from the install folder'
    }
    Test-Case 'the plan leaves an OpenRGB that runs from somewhere else alone' {
        $plan = @(Get-OpenRgbStopPlan -OpenRgbDir 'C:\app\openrgb' -Processes @(
            [pscustomobject]@{ Id = 21; Path = 'C:\Users\me\OpenRGB\OpenRGB.exe' }
            [pscustomobject]@{ Id = 22; Path = 'C:\app\openrgb-old\OpenRGB.exe' }
        ))
        Assert-Equal (@($plan | Where-Object { $_.Stop }).Count) 0 'neither is under the install folder'
    }
    Test-Case 'the plan leaves an OpenRGB whose path cannot be read alone, and says why' {
        $plan = @(Get-OpenRgbStopPlan -OpenRgbDir 'C:\app\openrgb' -Processes @(
            [pscustomobject]@{ Id = 31; Path = '' }
        ))
        Assert-Equal $plan.Count 1
        Assert-True (-not $plan[0].Stop) 'a process that cannot be placed is not stopped'
        Assert-True ($plan[0].Why -match 'could not be read') 'the reason is named'
        Assert-True ($plan[0].Unreadable) 'it is flagged, so the update stops instead of carrying on'
    }
    Test-Case 'the plan stops an OpenRGB that runs from a leftover openrgb.old or openrgb.new beside the folder' {
        $plan = @(Get-OpenRgbStopPlan -OpenRgbDir 'C:\app\openrgb' -Processes @(
            [pscustomobject]@{ Id = 41; Path = 'C:\app\openrgb.old\OpenRGB.exe' }
            [pscustomobject]@{ Id = 42; Path = 'C:\app\openrgb.new\sub\OpenRGB.exe' }
            [pscustomobject]@{ Id = 43; Path = 'C:\app\openrgb-keep\OpenRGB.exe' }
        ))
        Assert-True ($plan[0].Stop -and $plan[1].Stop) 'both leftovers are stopped'
        Assert-True (-not $plan[2].Stop) 'a differently named neighbour is not'
    }
    Test-Case 'a path under the install folder is found, and the folder itself is not under itself' {
        Assert-True (Test-PathUnder -Path 'C:\app\openrgb\OpenRGB.exe' -Dir 'C:\app\openrgb') 'a file in it'
        Assert-True (Test-PathUnder -Path 'C:\app\openrgb\sub\a.dll' -Dir 'C:\app\openrgb\') 'a file in a subfolder'
        Assert-True (-not (Test-PathUnder -Path 'C:\app\openrgb' -Dir 'C:\app\openrgb')) 'the folder is not under itself'
        Assert-True (-not (Test-PathUnder -Path 'C:\app\openrgb-old\a.dll' -Dir 'C:\app\openrgb')) 'a neighbour is not under it'
        Assert-True (Test-PathUnder -Path 'C:\app\OpenRGB\a.dll' -Dir 'C:\app\openrgb') 'the folder is matched case-insensitively'
    }
    Test-Case 'the OpenRGB folders of an install are the openrgb tree and its leftovers, and nothing else' {
        $install = Join-Path $dir 'trees'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb') -Marker 'live'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.old') -Marker 'older'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.new') -Marker 'staged'
        New-Item -ItemType Directory -Path (Join-Path $install 'bin') -Force | Out-Null
        # The real uninstall script is what asks: the folders it keeps are the OpenRGB tree and
        # its leftovers, and nothing else.
        $r = Invoke-UninstallSandbox 'trees1' -OpenRgbStub
        Assert-True (Test-Path -LiteralPath (Join-Path $r.Install 'openrgb\OpenRGB.exe')) 'the live tree is kept'
        Assert-True (Test-Path -LiteralPath (Join-Path $r.Install 'openrgb.old\OpenRGB.exe')) 'the leftover is kept'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $r.Install 'bin'))) 'another folder is not one of them'
    }

    # ---- the real stop: a fake OpenRGB under a temp install folder ----
    Test-Case 'the bundled OpenRGB is stopped before the install folder is touched' {
        $install = Join-Path $dir 'install'
        $fake = Start-FakeOpenRgb -OpenRgbDir (Join-Path $install 'openrgb')
        $script:fakes += $fake
        try {
            $lines = @((Stop-BundledOpenRgb -InstallDir $install).Lines)
            $stopped = @($lines | Where-Object { $_ -match "pid $($fake.Id)" -and $_ -match 'stopped the bundled OpenRGB' })
            Assert-Equal $stopped.Count 1 "one line for the stopped process: $($lines -join ' | ')"
            Assert-True (-not (Get-Process -Id $fake.Id -ErrorAction SilentlyContinue)) 'the fake OpenRGB is gone'
        } finally {
            Stop-Process -Id $fake.Id -Force -ErrorAction SilentlyContinue
        }
    }

    # ---- the swap: the folder is never half ----
    Test-Case 'the OpenRGB folder is replaced whole' {
        $install = Join-Path $dir 'swap1'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        [System.IO.File]::WriteAllText((Join-Path $live 'left-over.dll'), 'from an older install')
        $src = Join-Path $dir 'swap1-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'swap1.zip')

        $out = Install-OpenRgbTree -Zip $zip -InstallDir $install

        Assert-Equal $out.Path $live
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'OpenRGB.exe'))) 'OpenRGB.exe new'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'platforms\qwindows.dll'))) 'qwindows new'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $live 'left-over.dll'))) 'nothing of the old tree is left in it'
        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'the new tree, whole'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.new'))) 'the staging folder is gone'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.old'))) 'the old tree is gone'
    }
    # ---- the real lock: a RUNNING OpenRGB started from the folder (#60) ----
    # Windows lets a folder whose OpenRGB.exe is running be RENAMED, and refuses only to delete the
    # image. So the swap itself "succeeds" under a stray; the refusal has to come before it.
    Test-Case 'a running OpenRGB in the live folder stops the update before anything is changed' {
        $install = Join-Path $dir 'swap2'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        $src = Join-Path $dir 'swap2-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'swap2.zip')
        $fake = Start-FakeOpenRgb -OpenRgbDir $live
        $script:fakes += $fake
        $before = @(Get-ChildItem -LiteralPath $install -Recurse -File | ForEach-Object { $_.FullName.Substring($install.Length) + ':' + $_.Length }) -join '|'

        $threw = $false
        try { Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update says it cannot carry on while OpenRGB runs from the folder'
        Assert-True ($why -match "pid $($fake.Id)") "the message names the pid: $why"
        Assert-True ($why -match 'Nothing was changed') "the message says nothing was changed: $why"
        Assert-True ($why -match 'Close OpenRGB') "the message says what to do: $why"
        $after = @(Get-ChildItem -LiteralPath $install -Recurse -File | ForEach-Object { $_.FullName.Substring($install.Length) + ':' + $_.Length }) -join '|'
        Assert-Equal $after $before 'the install folder is exactly as it was'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.old'))) 'the live folder was not moved aside'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.new'))) 'nothing was unpacked'
        Assert-True ([bool](Get-Process -Id $fake.Id -ErrorAction SilentlyContinue)) 'the running OpenRGB was left alone'
        $fake.Kill()
    }
    Test-Case 'a leftover openrgb.old holding a running OpenRGB stops the update with the pid' {
        $install = Join-Path $dir 'swap2b'
        $live = Join-Path $install 'openrgb'
        $old = Join-Path $install 'openrgb.old'
        New-OpenRgbTree -Root $live -Marker 'live'
        New-OpenRgbTree -Root $old -Marker 'stray'
        $src = Join-Path $dir 'swap2b-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'swap2b.zip')
        $fake = Start-FakeOpenRgb -OpenRgbDir $old
        $script:fakes += $fake

        $threw = $false
        try { Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update stops'
        Assert-True ($why -match "pid $($fake.Id)") "the message names the pid of the stray: $why"
        Assert-True ($why -match 'Nothing was changed') "the message says nothing was changed: $why"
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'platforms\qwindows.dll'))) 'qwindows live' 'the live folder is untouched'
        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'the live folder is whole'
        Assert-True (Test-Path -LiteralPath (Join-Path $old 'platforms\qwindows.dll')) 'the leftover folder is not half deleted'
        $fake.Kill()
    }
    Test-Case 'the stop also stops an OpenRGB that runs from a leftover openrgb.old' {
        $install = Join-Path $dir 'stopsib'
        $fake = Start-FakeOpenRgb -OpenRgbDir (Join-Path $install 'openrgb.old')
        $script:fakes += $fake
        $lines = @((Stop-BundledOpenRgb -InstallDir $install).Lines)
        Assert-True (-not (Get-Process -Id $fake.Id -ErrorAction SilentlyContinue)) "the stray in openrgb.old is gone: $($lines -join ' | ')"
        Assert-Equal @($lines | Where-Object { $_ -match "pid $($fake.Id)" -and $_ -match 'stopped' }).Count 1 'one line names it'
    }
    Test-Case 'an OpenRGB whose path cannot be read stops the update, and nothing is stopped or changed' {
        $install = Join-Path $dir 'blind'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        $bystander = Start-FakeOpenRgb -OpenRgbDir (Join-Path $install 'openrgb.old')
        $script:fakes += $bystander
        $script:stopped = @()
        # The plan's input is a list of id and path; here the path of a real running OpenRGB reads back empty.
        function Get-OpenRgbProcessList { @([pscustomobject]@{ Id = $bystander.Id; Path = '' }) }
        function Get-Service { param([string]$Name) New-FakeService }
        function Stop-Service { param([string]$Name, [switch]$Force) $script:stopped += "stopped service $Name" }
        function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) if ($Id -eq $bystander.Id) { return $bystander } }
        function Stop-Process { param([int]$Id, [switch]$Force, [switch]$ErrorAction) }

        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'a refusal, not a log line'
        Assert-True ($why -match "pid $($bystander.Id)") "names the pid: $why"
        Assert-True ($why -match 'Nothing was changed') "says nothing was changed: $why"
        Assert-Equal ($script:stopped -join '|') '' 'nothing was stopped: the service and the app are still running'
        Assert-True ([bool](Get-Process -Id $bystander.Id -ErrorAction SilentlyContinue)) 'nothing was stopped'
        $src = Join-Path $dir 'blind-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'blind.zip')
        Assert-Throws { Install-OpenRgbTree -Zip $zip -InstallDir $install } 'Nothing was changed'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'OpenRGB.exe'))) 'OpenRGB.exe old' 'the folder is untouched'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.new'))) 'nothing was unpacked'
        $bystander.Kill()
    }
    Test-Case 'an OpenRGB that would not stop is a refusal, not a log line' {
        $install = Join-Path $dir 'stuck'
        $fake = Start-FakeOpenRgb -OpenRgbDir (Join-Path $install 'openrgb')
        $script:fakes += $fake
        $script:stopped = @()
        # Stop-Process that changes nothing: the process stays.
        function Stop-Process { param([int]$Id, [switch]$Force, [switch]$ErrorAction) }
        function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) if ($Id -eq $fake.Id) { return $fake } }
        function Get-Service { param([string]$Name) New-FakeService }
        function Stop-Service { param([string]$Name, [switch]$Force) $script:stopped += "stopped service $Name" }
        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update stops'
        Assert-True ($why -match "pid $($fake.Id)") "names the pid: $why"
        Assert-True ($why -notmatch 'Nothing was changed') "it must not claim that nothing was changed: $why"
        $fake.Kill()
    }
    Test-Case 'a process list that cannot be read is a refusal, not an empty list' {
        function Get-CimInstance { [CmdletBinding()] param($ClassName, $Filter) Write-Error 'WMI is down' }
        Assert-Throws { Get-OpenRgbProcessList } 'could not list'
        Assert-Throws { Stop-BundledOpenRgb -InstallDir (Join-Path $dir 'wmi') } 'Nothing was changed'
    }
    Test-Case 'a folder left half by an earlier failed install is replaced whole' {
        $install = Join-Path $dir 'swap3'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        # The seven files an earlier failed update deleted are gone; the rest is still there.
        Remove-Item -LiteralPath (Join-Path $live 'platforms\qwindows.dll') -Force
        Remove-Item -LiteralPath (Join-Path $live 'imageformats\qgif.dll') -Force
        $src = Join-Path $dir 'swap3-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'swap3.zip')

        Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null

        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'every file is back'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'platforms\qwindows.dll'))) 'qwindows new'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'imageformats\qgif.dll'))) 'qgif new'
    }
    Test-Case 'a tree that is not OpenRGB is refused, and the live folder is left alone' {
        $install = Join-Path $dir 'swap4'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        $src = Join-Path $dir 'swap4-src'
        New-Item -ItemType Directory -Path $src -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $src 'readme.txt'), 'not OpenRGB')
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'swap4.zip')

        Assert-Throws { Install-OpenRgbTree -Zip $zip -InstallDir $install } 'OpenRGB.exe'
        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'the live folder is untouched'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.new'))) 'nothing is left half unpacked'
    }
    Test-Case 'the swap runs again after itself, and after a folder left over by a failed run' {
        $install = Join-Path $dir 'swap5'
        $live = Join-Path $install 'openrgb'
        $src = Join-Path $dir 'swap5-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'swap5.zip')
        Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null
        # The leftovers of a run that failed half way.
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.new') -Marker 'stale'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.old') -Marker 'stale'

        Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null

        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'the tree is whole'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.new'))) 'the staging folder is gone'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.old'))) 'the retired folder is gone'
    }
    # ---- never delete the only whole copy ----
    Test-Case 'a crash between the two moves is put right by the next run, new zip or not' {
        $install = Join-Path $dir 'crash1'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.old') -Marker 'old'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.new') -Marker 'new-half'
        # openrgb itself is gone: the run died between "live to old" and "new to live".
        $src = Join-Path $dir 'crash1-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'crash1.zip')
        Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null
        $live = Join-Path $install 'openrgb'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'OpenRGB.exe'))) 'OpenRGB.exe new'
        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'whole'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.old'))) 'no leftover'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $install 'openrgb.new'))) 'no leftover'
    }
    Test-Case 'a crash between the two moves, then a run that fails, still leaves the old OpenRGB whole' {
        $install = Join-Path $dir 'crash2'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.old') -Marker 'old'
        $src = Join-Path $dir 'crash2-src'
        New-Item -ItemType Directory -Path $src -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $src 'readme.txt'), 'not OpenRGB')
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'crash2.zip')
        Assert-Throws { Install-OpenRgbTree -Zip $zip -InstallDir $install } 'OpenRGB.exe'
        $live = Join-Path $install 'openrgb'
        Assert-True (Test-Path -LiteralPath $live) 'openrgb is back'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'OpenRGB.exe'))) 'OpenRGB.exe old' 'and it is the whole old tree'
        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'whole'
    }
    Test-Case 'a leftover openrgb.old is not deleted before the new tree is unpacked and checked' {
        $install = Join-Path $dir 'keep1'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb') -Marker 'live'
        New-OpenRgbTree -Root (Join-Path $install 'openrgb.old') -Marker 'older'
        $src = Join-Path $dir 'keep1-src'
        New-Item -ItemType Directory -Path $src -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $src 'readme.txt'), 'not OpenRGB')
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'keep1.zip')
        Assert-Throws { Install-OpenRgbTree -Zip $zip -InstallDir $install } 'OpenRGB.exe'
        Assert-Equal (@(Get-ChildItem -LiteralPath (Join-Path $install 'openrgb.old') -Recurse -File).Count) 3 'the older copy is still there'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $install 'openrgb\OpenRGB.exe'))) 'OpenRGB.exe live' 'and so is the live one'
    }
    Test-Case 'a rename that fails and a rollback that fails say what really happened' {
        $install = Join-Path $dir 'roll1'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        $src = Join-Path $dir 'roll1-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'roll1.zip')
        # The new folder cannot be moved into place, and the old one cannot be moved back.
        function Move-OpenRgbDir {
            param([string]$From, [string]$To)
            if ($To -ieq $script:rollLive) { throw 'simulated: the folder is busy' }
            [System.IO.Directory]::Move($From, $To)
        }
        $script:rollLive = $live
        $threw = $false
        try { Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update fails'
        Assert-True ($why -notmatch 'was put back\.') "it does not claim the old folder was put back: $why"
        Assert-True ($why -match 'could not be put back') "it says the old folder is not back: $why"
        Assert-True (Test-Path -LiteralPath (Join-Path $install 'openrgb.old\OpenRGB.exe')) 'the whole old tree is in openrgb.old'
        Assert-True (-not (Test-Path -LiteralPath $live)) 'openrgb is missing, as the message says'
    }
    Test-Case 'a rename that fails and a rollback that works say the old folder was put back' {
        $install = Join-Path $dir 'roll2'
        $live = Join-Path $install 'openrgb'
        New-OpenRgbTree -Root $live -Marker 'old'
        $src = Join-Path $dir 'roll2-src'
        New-OpenRgbTree -Root $src -Marker 'new'
        $zip = New-OpenRgbZip -SourceDir $src -ZipPath (Join-Path $dir 'roll2.zip')
        function Move-OpenRgbDir {
            param([string]$From, [string]$To)
            if ($From -like '*openrgb.new') { throw 'simulated: the folder is busy' }
            [System.IO.Directory]::Move($From, $To)
        }
        $threw = $false
        try { Install-OpenRgbTree -Zip $zip -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update fails'
        Assert-True ($why -match 'The old folder was put back\.') "it says so: $why"
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $live 'OpenRGB.exe'))) 'OpenRGB.exe old' 'and it is'
        Assert-Equal (@(Get-ChildItem -LiteralPath $live -Recurse -File).Count) 3 'whole'
    }
    Test-Case 'the setup script swaps the tree instead of deleting the live folder in place' {
        $src = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-elevated.ps1'))
        Assert-True ($src -match 'Install-OpenRgbTree') 'the setup uses the swap'
        Assert-True ($src -notmatch 'Remove-Item -LiteralPath \$orgb') 'the live folder is never deleted in place'
        Assert-True ($src -match 'Stop-CanvasRgbRunning -InstallDir \$InstallDir') 'the bundled OpenRGB is stopped first'
        $un = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\uninstall-elevated.ps1'))
        Assert-True ($un -match 'Stop-BundledOpenRgb -InstallDir \$InstallDir') 'the uninstall stops it too'
    }

    # ---- round 3: "Nothing was changed" has to be true ----
    Test-Case 'an OpenRGB that cannot be placed stops the update before the service is stopped, so nothing was changed' {
        $install = Join-Path $dir 'order1'
        $script:stopped = @()
        # An OpenRGB whose path cannot be read: Setup cannot tell whether it holds files it must replace.
        function Get-OpenRgbProcessList { @([pscustomobject]@{ Id = 9101; Path = '' }) }
        function Get-Service { param([string]$Name) New-FakeService }
        function Stop-Service { param([string]$Name, [switch]$Force) $script:stopped += "stopped service $Name" }
        function Start-Service { param([string]$Name) $script:stopped += "started service $Name" }
        function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) }
        function Stop-Process { param([int]$Id, [switch]$Force, [switch]$ErrorAction) $script:stopped += "stopped pid $Id" }

        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update refuses'
        Assert-True ($why -match 'pid 9101') "it names the pid: $why"
        Assert-True ($why -match 'Nothing was changed') "it says nothing was changed: $why"
        Assert-Equal ($script:stopped -join '|') '' 'the service and the app were not stopped, so nothing was changed'
    }
    Test-Case 'a stop that did not complete says canvas-rgb was stopped, and not that nothing was changed' {
        $install = Join-Path $dir 'order2'
        $fake = Start-FakeOpenRgb -OpenRgbDir (Join-Path $install 'openrgb')
        $script:fakes += $fake
        $script:stopped = @()
        # Stop-Process that changes nothing: the OpenRGB stays.
        function Stop-Process { param([int]$Id, [switch]$Force, [switch]$ErrorAction) }
        function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) if ($Id -eq $fake.Id) { return $fake } }
        function Get-Service { param([string]$Name) New-FakeService }
        function Stop-Service { param([string]$Name, [switch]$Force) $script:stopped += "stopped service $Name" }

        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update stops'
        Assert-True ($why -match "pid $($fake.Id)") "it names the pid: $why"
        Assert-True ($why -match 'canvas-rgb was stopped') "it says what state the PC is in: $why"
        Assert-True ($why -notmatch 'Nothing was changed') "it must not claim that nothing was changed: $why"
        Assert-True ($why -match 'Close OpenRGB') "it says what to do: $why"
        Assert-True (($script:stopped -join '|') -match 'stopped service') 'the service was stopped for the update'
        $fake.Kill()
    }
    Test-Case 'the real process list reads an OpenRGB whose path cannot be read, and the update stops for it' {
        $install = Join-Path $dir 'order3'
        $script:stopped = @()
        # The CIM and Get-Process layer is stubbed, not the function: the real
        # Get-OpenRgbProcessList runs and finds the path unreadable.
        function Get-CimInstance { param($ClassName, $Filter) [pscustomobject]@{ ProcessId = 4242; ExecutablePath = '' } }
        function Get-Process { [CmdletBinding()] param([string]$Name, [int]$Id) if ($Id -eq 4242) { return [pscustomobject]@{ Path = '' } } }
        function Get-Service { param([string]$Name) New-FakeService }
        function Stop-Service { param([string]$Name, [switch]$Force) $script:stopped += "stopped service $Name" }
        function Stop-Process { param([int]$Id, [switch]$Force, [switch]$ErrorAction) }
        # The real function, with the stubbed layer under it. The suite's own filter (which hides
        # the owner's OpenRGB) is not used here: the stubbed layer can only ever return this fake.
        function Get-OpenRgbProcessList { @(& $script:realProcessList) }

        $list = @(& $script:realProcessList)
        Assert-Equal $list.Count 1 'one OpenRGB is running'
        Assert-Equal $list[0].Id 4242 'with its pid'
        Assert-Equal $list[0].Path '' 'and its path could not be read'
        $plan = @(Get-OpenRgbStopPlan -OpenRgbDir (Join-Path $install 'openrgb') -Processes $list)
        Assert-True $plan[0].Unreadable 'the plan flags it, so the update stops instead of carrying on'
        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update refuses'
        Assert-True ($why -match 'Nothing was changed') "it says nothing was changed: $why"
        Assert-Equal ($script:stopped -join '|') '' 'nothing was stopped'
    }
    Test-Case 'the uninstall keeps the OpenRGB folder whole when an OpenRGB in it could not be stopped' {
        $r = Invoke-UninstallSandbox 'uninst1' -OpenRgbStub
        Assert-True ($r.Out -match 'was kept whole and not deleted') "it says the folder was kept: $($r.Out)"
        Assert-True (Test-Path -LiteralPath (Join-Path $r.Install 'openrgb\OpenRGB.exe')) 'the OpenRGB folder is still there, whole'
        Assert-True (Test-Path -LiteralPath (Join-Path $r.Install 'openrgb.old\OpenRGB.exe')) 'the leftover is still there, whole'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $r.Install 'canvas-rgbd.exe'))) 'everything else was removed'
        Assert-Equal $r.Code 3 'the run ends "finished, except"'
    }
    Test-Case 'the Inno uninstaller does not delete the OpenRGB tree behind the script back' {
        $iss = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss'))
        $m = [regex]::Match($iss, '(?s)\[UninstallDelete\].*?(?=\r?\n\[)')
        Assert-True $m.Success 'the [UninstallDelete] section is found'
        $entries = @([regex]::Matches($m.Value, '(?m)^\s*Type:.*$') | ForEach-Object { $_.Value })
        Assert-True ($entries.Count -gt 0) 'the section has entries'
        Assert-True (-not (($entries -join ' ') -match 'openrgb')) 'no entry names the OpenRGB tree: the script decides'
    }
    # ---- round 4: restart only what this run stopped; the true state in every refusal; the uninstall reads first ----
    Test-Case 'a service that was stopped on purpose is not started again by a refusal at step 1' {
        $r = Invoke-StopCanvasSandbox 'svc1' -ServiceStatus 'Stopped'
        Assert-Equal $r.Code 1 "the update refuses: $($r.Out)"
        Assert-True ($r.Out -match 'pid 4242') "it names the pid: $($r.Out)"
        Assert-True ($r.Out -notmatch 'CALL Start-Service') "Start-Service was not called: $($r.Out)"
        Assert-True ($r.Out -notmatch 'CALL Stop-Service') "nothing was stopped: $($r.Out)"
    }
    Test-Case 'a service this run stopped is started again when the update then fails' {
        $r = Invoke-StopCanvasSandbox 'svc2' -ServiceStatus 'Running' -Stuck
        Assert-Equal $r.Code 1 "the update fails: $($r.Out)"
        Assert-True ($r.Out -match 'CALL Stop-Service') "the service was stopped for the update: $($r.Out)"
        Assert-True ($r.Out -match 'CALL Start-Service') "Start-Service was called: $($r.Out)"
    }
    Test-Case 'a marker that cannot be written stops the update before the copy, and the service is started again' {
        $r = Invoke-StopCanvasSandbox 'svc3' -ServiceStatus 'Running' -MarkerBlocked
        Assert-Equal $r.Code 1 "the update stops before anything is copied: $($r.Out)"
        Assert-True ($r.Out -match 'CALL Stop-Service') "the service was stopped for the update: $($r.Out)"
        Assert-True ($r.Out -match 'CALL Start-Service') "Start-Service was called: $($r.Out)"
    }
    Test-Case 'both elevated scripts pass what the stop reported back to the restart' {
        foreach ($f in 'setup-elevated.ps1', 'stop-canvas.ps1') {
            $src = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot "..\$f"))
            Assert-True ($src -match 'Stop-CanvasRgbRunning[^\r\n]*-Result \$stopState') "$f hands the result to the stop"
        }
        $stop = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\stop-canvas.ps1'))
        Assert-True ($stop -match 'Start-CanvasRgbService -WasRunning \$stopState\.ServiceWasRunning') 'stop-canvas restarts only what it stopped'
        $setup = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-elevated.ps1'))
        # The elevated step restarts what it stopped, and what the Inno installer's first step
        # stopped: that step finds the service already stopped and cannot see that for itself.
        Assert-True ($setup -match '\$wasRunning = \(\$stopState\.ServiceWasRunning -or \[bool\]\$StoppedRunningService\)') 'the elevated step counts what the first step stopped'
        Assert-True ($setup -match 'Start-CanvasRgbService -WasRunning \$wasRunning') 'the elevated step restarts only what this run stopped'
        Assert-True ($setup -match 'Stop-CanvasRgbRunning[^\r\n]*-StoppedRunningService:\$StoppedRunningService') 'the elevated step hands the switch to the stop'
    }
    Test-Case 'in Inno mode a refusal at step 1 says the new files are in place and the OpenRGB folder was left as it was' {
        $install = Join-Path $dir 'inno1'
        function Get-OpenRgbProcessList { @([pscustomobject]@{ Id = 9301; Path = '' }) }
        function Get-Service { param([string]$Name) $s = New-FakeService; $s.Status = 'Stopped'; $s }
        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install -CopiedNote 'The new program files are already in place' | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update refuses'
        Assert-True ($why -match 'new program files are already in place') "it says the files are in place: $why"
        Assert-True ($why -match 'OpenRGB folder was left as it was') "it says the OpenRGB folder was left as it was: $why"
        Assert-True ($why -notmatch 'Nothing was changed') "it must not claim that nothing was changed: $why"
    }
    Test-Case 'in Inno mode a process list that cannot be read says the same true state' {
        $install = Join-Path $dir 'inno2'
        function Get-CimInstance { [CmdletBinding()] param($ClassName, $Filter) Write-Error 'WMI is down' }
        function Get-OpenRgbProcessList { param([string]$State = '', [string]$Retry = 'run setup again') & $script:realProcessList -State $State -Retry $Retry }
        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install -CopiedNote 'The new program files are already in place' | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update refuses'
        Assert-True ($why -match 'could not list') "it names the cause: $why"
        Assert-True ($why -match 'new program files are already in place') "it says the files are in place: $why"
        Assert-True ($why -notmatch 'Nothing was changed') "it must not claim that nothing was changed: $why"
    }
    Test-Case 'the uninstall reads the OpenRGB list before it deletes anything, and says the true state when it cannot' {
        $un = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\uninstall-elevated.ps1'))
        $iRead = $un.IndexOf('Get-OpenRgbProcessList')
        $iDel = $un.IndexOf('Remove-CanvasRgbService')
        Assert-True ($iRead -gt 0 -and $iDel -gt 0 -and $iRead -lt $iDel) 'the list is read before the service is deleted'
        $r = Invoke-UninstallSandbox 'uninst2' -CimFails
        Assert-True ($r.Out -match 'could not list') "it names the cause: $($r.Out)"
        Assert-True ($r.Out -notmatch 'run setup again') "it must not tell an uninstall to run setup: $($r.Out)"
        Assert-True ($r.Out -match 'run the uninstall again') "it says to run the uninstall again: $($r.Out)"
        Assert-True (Test-Path -LiteralPath (Join-Path $r.Install 'openrgb\OpenRGB.exe')) 'the OpenRGB folder is untouched'
        Assert-True (Test-Path -LiteralPath (Join-Path $r.Install 'canvas-rgbd.exe')) 'nothing was removed'
        Assert-Equal $r.Code 1 'the uninstall refuses'
    }
    Test-Case 'the Inno installer keeps the earlier result file until it has its own, and a finished run by hand ends it (#950)' {
        $prep = Get-IssFunction 'function PrepareToInstall'
        Assert-True ($prep -notmatch 'update-result\.json') "a refusal or a killed run leaves the report: $prep"
        Assert-True ($prep -match 'Nothing was copied') 'the refusal says that nothing was copied'
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($deinit -match 'if Ok and \(not IsUpdateRun\) then DeleteFile\(ExpandConstant\(''\{app\}\\update-result\.json''\)\)') $deinit
    }

    # ---- round 5: the hand-off between the two Inno steps ----
    Test-Case 'an Inno update that stops a running service starts it again when the elevated step fails' {
        $r = Invoke-InnoUpdateSandbox 'inno-a' 'Running'
        Assert-Equal $r.Code1 0 "the first step stopped canvas-rgb: $($r.Out1)"
        Assert-True ($r.Out2 -match 'extracted OpenRGB to') "the files were in place before the failure: $($r.Out2)"
        Assert-True ($r.Out2 -match 'PawnIO installer refused') "it failed late, after the copy: $($r.Out2)"
        Assert-Equal $r.Code2 1 "the elevated step fails: $($r.Out2)"
        Assert-Equal $r.Starts 1 "the service is started again once: $($r.Out2)"
        Assert-True $r.Marked 'the first step wrote the marker: the .iss reads it'
    }
    Test-Case 'an Inno update that finds the service stopped does not start it again' {
        $r = Invoke-InnoUpdateSandbox 'inno-b' 'Stopped'
        Assert-Equal $r.Code1 0 "the first step found canvas-rgb stopped: $($r.Out1)"
        Assert-True (-not $r.Marked) 'there is no marker: this run stopped nothing'
        Assert-Equal $r.Code2 1 "the elevated step fails: $($r.Out2)"
        Assert-Equal $r.Starts 0 "the service is not started again: $($r.Out2)"
    }
    Test-Case 'the Inno installer hands the marker of the first step to the elevated step' {
        $iss = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss'))
        Assert-True ($iss -match [regex]::Escape("LoadStringFromFile(StoppedServiceMarkerPath")) 'the .iss reads the marker the first step wrote'
        Assert-True ($iss -match 'stoppedByThisRun=yes') 'the marker says what it is for'
        Assert-True ($iss -match [regex]::Escape("{commonappdata}\canvas-rgb\stopped-service.marker")) 'the marker is in the machine home'
        Assert-True ($iss -match "' -StoppedRunningService'") 'the switch is passed to the elevated step'
        # The scripts and the .iss must agree on the name of the marker and on what it says.
        $lib = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\lib.ps1'))
        Assert-True ($lib -match "'stopped-service\.marker'") 'the marker has one name in the scripts'
        Assert-True ($lib -match 'stoppedByThisRun=yes') 'the marker says the same thing in the scripts'
        $stop = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\stop-canvas.ps1'))
        Assert-True ($stop -match 'Set-StoppedServiceMarker') 'the first step writes the marker'
        Assert-True ($stop -match 'Clear-StoppedServiceMarker') 'a marker from an earlier run is cleared'
        $setup = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-elevated.ps1'))
        Assert-True ($setup -match '\[switch\]\$StoppedRunningService') 'the elevated step takes the switch'
    }
    Test-Case 'a failed self-restart leaves the plain sentence the installer shows in its final note (#77)' {
        # The stop step fails after it stopped a running service, and the service refuses to start
        # again. Today that is only a line in the log. The person must read it in Setup's final note.
        $r = Invoke-StopCanvasSandbox 'stop77-fail' -ServiceStatus 'Running' -MarkerBlocked -StartFails
        Assert-Equal $r.Code 1 "the stop fails: $($r.Out)"
        Assert-True (Test-Path -LiteralPath $r.RestartNote) "the note the installer reads is written: $($r.Out)"
        $words = [System.IO.File]::ReadAllText($r.RestartNote)
        Assert-True ($words -match 'could not be started again after setup failed') "it says what failed: $words"
        Assert-True ($words -match 'Run setup again') "it says what to do: $words"
        # The installer must actually read that marker into the note, not just leave it on disk.
        $iss = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss'))
        Assert-True ($iss -match [regex]::Escape("{commonappdata}\canvas-rgb\restart-failed.marker")) 'the installer reads the marker the stop step wrote'
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($deinit -match 'RestartFailedNote') "the installer puts its words in the final note: $deinit"
        # Only a marker this run wrote: a cancel or an early failure never reached the stop step (#77 review).
        Assert-True ($deinit -match 'if FStopStepRan then Note := RestartFailedNote') "a stale marker is never shown: $deinit"
        $prep = Get-IssFunction 'function PrepareToInstall'
        Assert-True ($prep.IndexOf('FStopStepRan := True') -gt $prep.IndexOf('DeleteFile(RestartFailedNotePath)')) 'the flag is set after the stale marker is deleted'
        # A restart that worked must leave no note, or a later failure would show a false one.
        $ok = Invoke-StopCanvasSandbox 'stop77-ok' -ServiceStatus 'Running' -NoOpenRgb
        Assert-Equal $ok.Code 0 "the stop succeeds: $($ok.Out)"
        Assert-True (-not (Test-Path -LiteralPath $ok.RestartNote)) 'a restart that worked leaves no note'
    }
    Test-Case 'the uninstall refusal names what was already stopped and removed' {
        $r = Invoke-UninstallSandbox 'uninst4' -CimFailsLate -FakeApp
        Assert-True ($r.Out -match 'could not list') "it names the cause: $($r.Out)"
        Assert-True ($r.Out -match 'There was no service, so none was stopped or removed') "it says what happened to the service: $($r.Out)"
        Assert-True ($r.Out -match 'the canvas-rgb programs were stopped \(canvas-rgb\)') "it names the programs it stopped: $($r.Out)"
        Assert-True ($r.Out -match 'The Installed apps entry and the Start menu shortcut were removed') "it names what else was removed: $($r.Out)"
    }
    Test-Case 'the changelog line for #60 covers updating and uninstalling' {
        $log = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\..\CHANGELOG.md')
        $line = @($log | Where-Object { $_ -match '\(#60\)' })
        Assert-Equal $line.Count 1 "one line for #60: $($line -join ' | ')"
        Assert-True ($line[0] -match 'Updating') "it covers updating: $($line[0])"
        Assert-True ($line[0] -match 'uninstalling') "it covers uninstalling: $($line[0])"
        Assert-True ($line[0] -match 'OpenRGB') "it says what is stopped: $($line[0])"
    }

    # ---- #65: an update that fails before the elevated step leaves canvas-rgb stopped ----
    # Get-IssFunction (the source of one Pascal routine, with every comment removed) is in
    # _assert.ps1: a comment can never satisfy a check.
    $issText = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss'))
    # The PowerShell the installer runs to start canvas-rgb again: the real script, against a
    # stubbed lib.ps1 (no real service, no real process). Every Start-Service it makes is printed
    # as a CALL line, and its exit code says what happened.
    function Invoke-RestartCanvasSandbox([string]$Name, [switch]$StoppedRunningService, [switch]$ElevatedStepRan, [switch]$CopyStarted, [switch]$StartFails, [switch]$NoService, [switch]$ServiceUpdate, [switch]$HoldOnly, [switch]$Held, [string]$StartType = 'Automatic', [switch]$SetServiceFails, [switch]$ScFails) {
        $root = Join-Path $dir $Name
        $scripts = Join-Path $root 'scripts'
        New-Item -ItemType Directory -Path $scripts -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\restart-canvas.ps1') -Destination $scripts
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $scripts
        $stubs = @"
function Test-IsAdmin { return `$true }
`$global:SvcStatus = 'Stopped'
function Get-Service { param(`$Name) `$s = [pscustomobject]@{ Name = 'canvas-rgb-svc'; Status = `$global:SvcStatus; StartType = `$global:SvcStartType }; `$s | Add-Member -MemberType ScriptMethod -Name WaitForStatus -Value { param(`$S, `$T) }; `$s }
function Start-Service { param(`$Name) `$global:SvcStatus = 'Running'; Write-Host 'CALL Start-Service' }
function Set-Service { param(`$Name, `$StartupType) Write-Host "CALL Set-Service `$StartupType"; `$global:SvcStartType = [string]`$StartupType }
function Invoke-ServiceDemandStart { param(`$Name) Write-Host 'CALL sc demand'; `$$(-not $ScFails) }
function Assert-MachineHomeSafe { param(`$Path) }
`$global:SvcStartType = '$StartType'
"@
        if ($SetServiceFails) { $stubs += "`r`nfunction Set-Service { param(`$Name, `$StartupType) throw 'access denied' }`r`n" }
        $pd = Join-Path $root 'PD'
        New-Item -ItemType Directory -Path (Join-Path $pd 'canvas-rgb') -Force | Out-Null
        $marker = Join-Path $pd 'canvas-rgb\service-hold.marker'
        if ($Held) { [System.IO.File]::WriteAllText($marker, 'held') }
        if ($StartFails) {
            # The service refuses to start again.
            $stubs += "`r`nfunction Start-Service { param(`$Name) Write-Host 'CALL Start-Service'; throw 'the service could not be started' }`r`n"
        }
        if ($NoService) {
            # There is no service object at all.
            $stubs += "`r`nfunction Get-Service { param(`$Name) }`r`n"
        }
        Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value $stubs
        $log = Join-Path $root 'restart.log'
        $sw = @()
        if ($StoppedRunningService) { $sw += '-StoppedRunningService' }
        if ($ElevatedStepRan) { $sw += '-ElevatedStepRan' }
        if ($CopyStarted) { $sw += '-CopyStarted' }
        if ($ServiceUpdate) { $sw += '-ServiceUpdate' }
        if ($HoldOnly) { $sw += '-HoldOnly' }
        # The machine home is a fake too: the record of a hold goes there.
        $cmd = '$env:ProgramData=''{3}''; & ''{0}'' {1} -LogFile ''{2}''; exit $LASTEXITCODE' -f (Join-Path $scripts 'restart-canvas.ps1'), ($sw -join ' '), $log, $pd
        $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
        return @{ Out = $out; Code = $LASTEXITCODE; Log = $(if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Raw } else { '' }); HoldMarker = (Test-Path -LiteralPath $marker) }
    }
    # ---- #950: every point where a service update can fail ----
    # Facts as the .iss hands them over. The service may run only when the folder's files are all
    # old or all new; a mix is left stopped and must not start with Windows either.
    $script:ServiceFailurePoints = @(
        @{ Point = 'preflight, folder check or download failed';   Stopped = $false; Elevated = $false; Copy = $false; Start = $true }
        @{ Point = 'the stop step failed';                         Stopped = $false; Elevated = $false; Copy = $false; Start = $true }
        @{ Point = 'after the stop, before the copy';              Stopped = $true;  Elevated = $false; Copy = $false; Start = $true }
        @{ Point = 'in the middle of the copy';                    Stopped = $true;  Elevated = $false; Copy = $true;  Start = $false }
        @{ Point = 'copied, the elevated step never ran';          Stopped = $true;  Elevated = $false; Copy = $true;  Start = $false }
        @{ Point = 'the elevated step ran and failed';             Stopped = $true;  Elevated = $true;  Copy = $true;  Start = $true }
    )
    Test-Case 'a failed service update starts the service only from a whole set of files (#950)' {
        $n = 0
        foreach ($p in $script:ServiceFailurePoints) {
            $n++
            $r = Invoke-RestartCanvasSandbox "svc950-$n" -ServiceUpdate -StoppedRunningService:$p.Stopped -ElevatedStepRan:$p.Elevated -CopyStarted:$p.Copy
            $starts = @([regex]::Matches($r.Out, 'CALL Start-Service')).Count
            $held = $r.Out -match 'CALL Set-Service Manual'
            if ($p.Start) {
                Assert-Equal $starts 1 "$($p.Point): started: $($r.Out)"
                Assert-Equal $r.Code 0 "$($p.Point): $($r.Out)"
                Assert-True (-not $held) "$($p.Point): start type untouched: $($r.Out)"
            } else {
                Assert-Equal $starts 0 "$($p.Point): not started: $($r.Out)"
                Assert-Equal $r.Code 2 "$($p.Point): $($r.Out)"
                Assert-True $held "$($p.Point): does not start with Windows either: $($r.Out)"
            }
        }
    }
    Test-Case 'a by-hand update that copied half never leaves the service to start with Windows (#950)' {
        foreach ($stopped in $true, $false) {
            $r = Invoke-RestartCanvasSandbox "hand950-$stopped" -StoppedRunningService:$stopped -CopyStarted
            Assert-Equal $r.Code 2 "$($r.Out)"
            Assert-True ($r.Out -match 'CALL Set-Service Manual') "held: $($r.Out)"
            Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "not started: $($r.Out)"
        }
    }
    Test-Case 'a first install that ends in the middle of the copy stopped nothing and says so (#950)' {
        $r = Invoke-RestartCanvasSandbox 'first950' -CopyStarted -NoService
        Assert-Equal $r.Code 3 "no message about a stopped canvas-rgb or old files: $($r.Out)"
        Assert-True ($r.Out -notmatch 'CALL') "nothing touched: $($r.Out)"
    }
    Test-Case 'the installer asks the one decision for a service update too, and starts nothing itself (#950)' {
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($deinit -notmatch 'start canvas-rgb-svc') 'no direct sc.exe start that skips the decision'
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        Assert-True ($restart -match 'if IsServiceUpdateRun then Args := Args \+ '' -ServiceUpdate''') 'the service update is named'
        Assert-True ($deinit.IndexOf('RestartCanvasRgb') -lt $deinit.IndexOf('WriteUpdateResult')) 'the message knows what became of the restart'
    }
    Test-Case 'the elevated step of the next install lets a held service start with Windows again (#950)' {
        $r = Invoke-InnoUpdateSandbox 'release950' -ServiceStatus 'Stopped' -HeldStartType
        Assert-True ($r.Out2 -match 'CALL Set-Service Automatic') "released even though this run failed later: $($r.Out2)"
        $other = Invoke-InnoUpdateSandbox 'release950-auto' -ServiceStatus 'Stopped'
        Assert-True ($other.Out2 -notmatch 'CALL Set-Service') "a service nobody held is not touched: $($other.Out2)"
    }

    Test-Case 'the hold is set before the first file is copied, and recorded (#950)' {
        $r = Invoke-RestartCanvasSandbox 'hold950' -HoldOnly
        Assert-True ($r.Out -match 'CALL Set-Service Manual') "held: $($r.Out)"
        Assert-True $r.HoldMarker 'and recorded, so only this hold is released later'
        Assert-Equal $r.Code 0 "$($r.Out)"
        Assert-True ($r.Out -notmatch 'CALL Start-Service') 'nothing is started'
        $own = Invoke-RestartCanvasSandbox 'hold950-own' -HoldOnly -StartType 'Manual'
        Assert-True ($own.Out -notmatch 'CALL' -and -not $own.HoldMarker) "a person's own Manual is not taken over: $($own.Out)"
        $body = Get-IssFunction 'procedure CurStepChanged'
        $atCopy = Get-GuardedStatement $body 'if CurStep = ssInstall'
        Assert-True ($atCopy -match 'HoldService') "at ssInstall: $atCopy"
        Assert-True ($atCopy -match '(?s)if IsUpdateRun then.*WriteUpdateResult\(False') "a killed update is reported as not finished: $atCopy"
        Assert-True ((Get-IssFunction 'procedure HoldService') -match '-HoldOnly') 'through the one script'
    }
    Test-Case 'a whole set of files releases only the hold this setup made (#950)' {
        $held = Invoke-RestartCanvasSandbox 'rel950' -StoppedRunningService -ElevatedStepRan -CopyStarted -StartType 'Manual' -Held
        Assert-True ($held.Out -match 'CALL Set-Service Automatic' -and -not $held.HoldMarker) "released: $($held.Out)"
        $own = Invoke-RestartCanvasSandbox 'rel950-own' -StoppedRunningService -ElevatedStepRan -CopyStarted -StartType 'Manual'
        Assert-True ($own.Out -notmatch 'CALL Set-Service') "the person's Manual stays: $($own.Out)"
        $r = Invoke-InnoUpdateSandbox 'rel950-elev' -ServiceStatus 'Stopped' -OwnManual
        Assert-True ($r.Out2 -notmatch 'CALL Set-Service') "also in the elevated step: $($r.Out2)"
    }
    Test-Case 'a script install releases a hold only once its own copy finished (#950)' {
        $early = Invoke-InnoUpdateSandbox 'script950-hash' -ServiceStatus 'Stopped' -HeldStartType -ScriptMode -BadHash
        Assert-True ($early.Code2 -ne 0 -and $early.Out2 -notmatch 'CALL Set-Service' -and $early.HoldMarker) "failed before its copy: the hold stays: $($early.Out2)"
        $half = Invoke-InnoUpdateSandbox 'script950-half' -ServiceStatus 'Running' -ScriptMode -MissingExe 'canvas-rgb-cli.exe'
        Assert-True ($half.Out2 -match 'CALL Set-Service Manual' -and $half.HoldMarker) "failed in its copy: held: $($half.Out2)"
        Assert-Equal $half.Starts 0 "and not started: $($half.Out2)"
        $held = $half.Out2.IndexOf('CALL Set-Service Manual')
        Assert-True ($held -ge 0 -and $held -lt $half.Out2.IndexOf('copied canvas-rgb.exe')) "held before the first file it copies: $($half.Out2)"
        $first = Invoke-InnoUpdateSandbox 'script950-first' -ServiceStatus 'Running' -ScriptMode -MissingExe 'canvas-rgbd.exe'
        Assert-True ($first.Out2 -notmatch 'CALL Set-Service' -and -not $first.HoldMarker) "nothing was copied, so nothing is held: $($first.Out2)"
        Assert-True ($first.Out2 -notmatch 'mix of the old') "and nothing is called a mix: $($first.Out2)"
        Assert-Equal $first.Starts 1 "the service that ran is started again: $($first.Out2)"
    }
    Test-Case 'the elevated step releases the hold as soon as it runs over a whole set (#950)' {
        $r = Invoke-InnoUpdateSandbox 'killed950' -ServiceStatus 'Stopped' -HeldStartType -Killed
        Assert-Equal $r.Code2 9 "ended where no catch runs: $($r.Out2)"
        Assert-True ($r.Out2 -match 'CALL Set-Service Automatic' -and -not $r.HoldMarker) "released first: $($r.Out2)"
    }
    Test-Case 'setup holds its running lock from the first copied file to its final report (#950)' {
        $copy = Get-GuardedStatement (Get-IssFunction 'procedure CurStepChanged') 'if CurStep = ssInstall'
        Assert-True ($copy.IndexOf('HoldRunningLock') -ge 0 -and $copy.IndexOf('HoldRunningLock') -lt $copy.IndexOf('WriteUpdateResult(False')) "before the report that is not final: $copy"
        Assert-True ((Get-IssFunction 'procedure HoldRunningLock') -match 'TFileStream\.Create\(ExpandConstant\(''\{app\}\\update-running\.lock''\), fmCreate or fmShareExclusive\)') 'an exclusive handle, gone when setup ends however it ends'
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($deinit.IndexOf('WriteUpdateResult(Ok, Msg)') -lt $deinit.IndexOf('FRunningLock.Free')) "released after the final report: $deinit"
    }
    Test-Case 'a restart script that was never extracted does not make a run that took nothing down say stopped (#950)' {
        # Every way out after "could not be started" is assumed must pass the line that takes it back.
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        $from = $restart.IndexOf('Result := 1;')
        $to = $restart.IndexOf('then Result := 3')
        Assert-True ($from -gt 0 -and $to -gt $from) "both are there: $restart"
        Assert-True ($restart.Substring($from, $to - $from) -notmatch '\bExit\b') "no way out in between: $restart"
    }
    Test-Case 'a finished update says so before its tray starts (#950)' {
        $body = Get-IssFunction 'procedure CurStepChanged'
        $ok = $body.IndexOf('if IsUpdateRun then WriteUpdateResult(True')
        Assert-True ($ok -gt $body.IndexOf('FScriptsOk := True') -and $ok -lt $body.IndexOf("'--after-update'")) "written between: $body"
    }
    Test-Case 'a hold that cannot be set is tried with sc.exe, and said plainly when that fails too (#950)' {
        $sc = Invoke-RestartCanvasSandbox 'k950' -StoppedRunningService -CopyStarted -SetServiceFails
        Assert-True ($sc.Out -match 'CALL sc demand') "sc.exe is the second try: $($sc.Out)"
        Assert-Equal $sc.Code 2 "$($sc.Out)"
        $no = Invoke-RestartCanvasSandbox 'k950-no' -StoppedRunningService -CopyStarted -SetServiceFails -ScFails
        Assert-Equal $no.Code 4 "$($no.Out)"
        Assert-True ($no.Log -match 'may still start it') "the log is true: $($no.Log)"
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($deinit -match 'RestartCode = 4 then\s+Note := ''[^;]*before you restart your PC') "the message is true: $deinit"
    }
    Test-Case 'canvas-rgb is called stopped only by a run that took something down (#950)' {
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        Assert-True ($restart -match 'if \(Result = 1\) and not \(FStoppedRunningService or FCopyStarted\) then Result := 3') $restart
    }

    # ---- #950: a by-hand setup never runs beside a hung one ----
    function Invoke-PreflightSandbox([string]$Name, [string]$MarkerText, [switch]$ServiceUpdate) {
        $root = Join-Path $dir $Name
        $scripts = Join-Path $root 'scripts'; $updates = Join-Path $root 'PD\canvas-rgb\updates'
        New-Item -ItemType Directory -Path $scripts, $updates -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\preflight.ps1'), (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $scripts
        Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value @'
function Test-IsAdmin { return $true }
function Assert-MachineHomeSafe { param($Path) }
function Test-OpenRgbLock { param($Path) @{ Ok = $true } }
'@
        if ($MarkerText) { [System.IO.File]::WriteAllText((Join-Path $updates 'update-pending.json'), $MarkerText) }
        $sw = if ($ServiceUpdate) { '-ServiceUpdate' } else { '' }
        $cmd = '$env:ProgramData=''{0}''; & ''{1}'' {2}; exit $LASTEXITCODE' -f (Join-Path $root 'PD'), (Join-Path $scripts 'preflight.ps1'), $sw
        $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
        return @{ Out = $out; Code = $LASTEXITCODE }
    }
    Test-Case 'a by-hand setup refuses while an earlier update still runs (#950)' {
        # This test's own process stands in for the running setup.
        $born = (Get-Process -Id $PID).StartTime.ToFileTimeUtc()
        $running = '{"setup_pid":' + $PID + ',"setup_created":' + $born + '}'
        $survivor = '{"setup_pid":0,"setup_created":0,"survivors":[[' + $PID + ',' + $born + ']]}'
        $unknown = '{"setup_pid":0,"setup_created":0,"survivors":[[' + $PID + ',0]]}'
        $n = 0
        foreach ($m in $running, $survivor, $unknown) {
            $n++
            $r = Invoke-PreflightSandbox "pre950-$n" $m
            Assert-Equal $r.Code 1 "$m : $($r.Out)"
            Assert-True ($r.Out -match 'earlier update is still running.*restart') "plain words: $($r.Out)"
        }
        $r = Invoke-PreflightSandbox 'pre950-svc' $running -ServiceUpdate
        Assert-Equal $r.Code 0 "the marker names a service update itself: $($r.Out)"
        $reused = '{"setup_pid":' + $PID + ',"setup_created":' + ($born + 1) + '}'
        $n = 0
        foreach ($m in $reused, '{"setup_pid":999999999,"setup_created":1}', 'not json', '') {
            $n++
            $r = Invoke-PreflightSandbox "pre950-ok$n" $m
            Assert-Equal $r.Code 0 "does not block: [$m] $($r.Out)"
        }
        $prep = Get-IssFunction 'function PrepareToInstall'
        Assert-True ($prep -match 'if IsServiceUpdateRun then Args := Args \+ '' -ServiceUpdate''') 'the installer says which kind of run it is'
        $src = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-elevated.ps1'))
        Assert-True ($src -match '(?s)if \(-not \$InnoMode\) \{\s+\$busy = Get-RunningUpdateRefusal') 'the script install asks too'
    }

    Test-Case 'the decision to start canvas-rgb again is made on the three facts, either way' {
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $true) 'restart'
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $true -CopyStarted $true) 'leave-stopped'
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $true -ElevatedStepRan $true) 'already-handled'
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $false) 'not-stopped'
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $false -CopyStarted $true) 'leave-stopped'
        Assert-Equal (Get-InstallRestartDecision) 'not-stopped'
    }
    Test-Case 'the installer starts canvas-rgb again when the update stopped it and no file was copied' {
        $r = Invoke-RestartCanvasSandbox 'restart-a' -StoppedRunningService
        Assert-Equal $r.Code 0 "the service runs again: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 1 "the service is started once: $($r.Out)"
        Assert-True ($r.Log -match 'canvas-rgb was started again') "it says so: $($r.Log)"
    }
    Test-Case 'a copy that started leaves canvas-rgb stopped, and says why' {
        $r = Invoke-RestartCanvasSandbox 'restart-b' -StoppedRunningService -CopyStarted
        Assert-Equal $r.Code 2 "the service is left stopped: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "the service is not started: $($r.Out)"
        Assert-True ($r.Log -match 'mix of the old and the new files') "it says why: $($r.Log)"
    }
    Test-Case 'the machine-wide step starts canvas-rgb itself, so it is not started a second time' {
        $r = Invoke-RestartCanvasSandbox 'restart-c' -StoppedRunningService -ElevatedStepRan
        Assert-Equal $r.Code 3 "there was nothing to start: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "the service is not started: $($r.Out)"
        Assert-True ($r.Log -match 'starts canvas-rgb itself') "it says why: $($r.Log)"
    }
    Test-Case 'a run that stopped nothing starts nothing' {
        $r = Invoke-RestartCanvasSandbox 'restart-d'
        Assert-Equal $r.Code 3 "there was nothing to start: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "the service is not started: $($r.Out)"
        Assert-True ($r.Log -match 'did not stop canvas-rgb') "it says why: $($r.Log)"
    }
    Test-Case 'a start that fails is said, and the exit code says it' {
        $r = Invoke-RestartCanvasSandbox 'restart-e' -StoppedRunningService -StartFails
        Assert-Equal $r.Code 1 "the start failed: $($r.Out)"
        Assert-True ($r.Log -match 'could not be started again') "it says so: $($r.Log)"
        Assert-True ($r.Log -notmatch 'canvas-rgb was started again') "it must not say it was started: $($r.Log)"
    }
    Test-Case 'a service that is not installed is not reported as started again, and the exit code says it' {
        $r = Invoke-RestartCanvasSandbox 'restart-h' -StoppedRunningService -NoService
        Assert-Equal $r.Code 1 "nothing could be started: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "nothing is started: $($r.Out)"
        Assert-True ($r.Log -match 'not installed') "it says why: $($r.Log)"
        Assert-True ($r.Log -notmatch 'canvas-rgb was started again') "it must not say it was started: $($r.Log)"
        # Exit 1 is the code the installer turns into "canvas-rgb is stopped and could not be started again".
        $restart = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($restart -match 'RestartCode = 1') 'the installer has a true note for exit 1'
    }
    Test-Case 'a canvas-rgb that is already running is not started a second time' {
        # The service runs again already: nothing is started, and the script says what it did (so
        # this test cannot pass by the script not running at all).
        $root = Join-Path $dir 'restart-f'
        $scripts = Join-Path $root 'scripts'
        New-Item -ItemType Directory -Path $scripts -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\restart-canvas.ps1') -Destination $scripts
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $scripts
        Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value @'
function Test-IsAdmin { return $true }
function Get-Service { param($Name) $s = [pscustomobject]@{ Name = 'canvas-rgb-svc'; Status = 'Running' }; $s | Add-Member -MemberType ScriptMethod -Name WaitForStatus -Value { param($S, $T) }; $s }
function Start-Service { param($Name) Write-Host 'CALL Start-Service' }
function Set-Service { param($Name, $StartupType) Write-Host "CALL Set-Service $StartupType" }
'@
        $log = Join-Path $root 'restart.log'
        $cmd = '$env:ProgramData=''{2}''; & ''{0}'' -StoppedRunningService -LogFile ''{1}''; exit $LASTEXITCODE' -f (Join-Path $scripts 'restart-canvas.ps1'), $log, (Join-Path $root 'PD')
        $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
        $r = @{ Out = $out; Code = $LASTEXITCODE; Log = (Get-Content -LiteralPath $log -Raw) }
        Assert-Equal $r.Code 0 "the service runs: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "nothing is started: $($r.Out)"
        Assert-True ($r.Log -match 'canvas-rgb was started again') "the script ran and said so: $($r.Log)"
    }
    Test-Case 'the installer starts canvas-rgb again when the update failed before the elevated step' {
        $body = Get-IssFunction 'procedure DeinitializeSetup'
        # The restart runs when the install did not finish, and what came of it is said to the
        # person: a service that could not be started, or one left stopped on purpose, is named.
        Assert-True ($body -match 'RestartCanvasRgb') 'the restart runs'
        $iRestart = $body.IndexOf('RestartCanvasRgb')
        $iExit = $body.IndexOf('if not IsUpdateRun then')
        Assert-True ($iRestart -gt 0 -and $iExit -gt $iRestart) 'the restart runs before the /UPDATE-only exit'
        Assert-True ($body -match 'canvas-rgb is stopped') 'the message says canvas-rgb is stopped'
        Assert-True ($body -match 'mix of the old and the new files') 'the message says why it was left stopped'
        Assert-True ($body -match 'Run setup again') 'the message says what to do'
    }
    # Whether the restart is inside the guard that says the install did not finish: the statement
    # the guard controls, not the branch after an else.
    $script:RestartGuard = 'if not Ok'
    function Test-RestartGuarded([string]$Body) {
        return ((Get-GuardedStatement $Body $script:RestartGuard) -match 'RestartCanvasRgb')
    }
    # The note for a restart that did not work is for codes 1 (could not start) and 2 (left
    # stopped on purpose) only. Code 3 means "nothing to start" and gets no note. The old check
    # only looked for the absence of two strings, so a `RestartCode > 0` rewrite passed it while
    # writing a note for 3 too (#77). Read the comparisons instead: exactly `= 1` and `= 2`,
    # no range or inequality operator that could take in 3.
    function Test-IssNoteOnlyForCodes12([string]$Body) {
        $comparisons = @([regex]::Matches($Body, 'RestartCode\s*(<>|>=|<=|=|>|<)\s*(\d+)') | ForEach-Object { $_.Value })
        if ($comparisons.Count -ne 4) { return $false }
        foreach ($code in 0, 1, 2, 4) {
            if (@($comparisons | Where-Object { $_ -match "RestartCode\s*=\s*$code" }).Count -ne 1) { return $false }
        }
        return $true
    }
    Test-Case 'a restart in the else branch of the guard is not inside the guard' {
        # Two mutants: the restart moved into the else branch, as a block and as a single
        # statement. Both used to pass because the guarded statement ran on through the else.
        $body = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True (Test-RestartGuarded $body) 'the real routine has the restart inside the guard'
        $m1 = '  if not Ok then begin Note := ''''; end else begin RestartCode := RestartCanvasRgb; end;'
        Assert-True (-not (Test-RestartGuarded $m1)) 'mutant 1 (the restart in an else block) must fail the wiring test'
        $m2 = '  if not Ok then Note := ''x'' else RestartCode := RestartCanvasRgb;'
        Assert-True (-not (Test-RestartGuarded $m2)) 'mutant 2 (the restart as the else statement) must fail the wiring test'
        # And a restart in the then branch, with an else after it, still passes.
        $ok = '  if not Ok then RestartCode := RestartCanvasRgb else Note := ''x'';'
        Assert-True (Test-RestartGuarded $ok) 'a restart in the then branch is inside the guard'
    }
    Test-Case 'the restart sits inside the guard that says the install did not finish' {
        # The call is bound to the guard, not merely somewhere after it: a restart that ran
        # whatever happened, or that ran after the /UPDATE-only exit, is caught here.
        $body = Get-IssFunction 'procedure DeinitializeSetup'
        $guard = $script:RestartGuard
        Assert-True ($body -match [regex]::Escape($guard)) "the guard is there: $body"
        $guarded = Get-GuardedStatement $body $guard
        Assert-True ($guarded -match 'RestartCanvasRgb') "the restart is inside the guard: [$guarded]"
        # The same guard must hold the outcome, so the message cannot claim more than happened.
        Assert-True ($guarded -match 'RestartCode') "the outcome is read inside the guard: [$guarded]"
    }
    Test-Case 'an install that finished starts nothing: the elevated step ran, the flag says finished, and the restart is behind that flag' {
        # What "finished" means in the Pascal: FScriptsOk is set True once both scripts succeeded,
        # DeinitializeSetup reads it into Ok, and the restart sits inside the guard (not Ok).
        $step = Get-IssFunction 'procedure CurStepChanged'
        Assert-Equal (@([regex]::Matches($step, 'FScriptsOk := True')).Count) 1 'finished is set in one place'
        $iElevated = $step.IndexOf('RunPs(ExpandConstant(''{app}\installer\setup-elevated.ps1'')')
        $iUser = $step.IndexOf('setup-user.ps1')
        $iOk = $step.IndexOf('FScriptsOk := True')
        Assert-True ($iElevated -gt 0 -and $iOk -gt $iElevated -and $iOk -gt $iUser) 'finished is set only after the elevated and the per-user steps'
        $body = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True ($body -match 'Ok := FScriptsOk') 'the routine reads the flag'
        Assert-Equal (@([regex]::Matches($body, 'RestartCanvasRgb')).Count) 1 'the restart is called once'
        Assert-True (Test-RestartGuarded $body) 'the restart is inside the guard that needs the install not to have finished'
        # And through the decision: a finished install ran the elevated step, and with that step
        # run the decision is never "restart", whatever else is true.
        foreach ($stopped in $true, $false) { foreach ($copy in $true, $false) {
            $d = Get-InstallRestartDecision -StoppedRunningService $stopped -ElevatedStepRan $true -CopyStarted $copy
            Assert-True ($d -ne 'restart') "stopped=$stopped copy=$copy gave [$d]"
        } }
        # The script, told the elevated step ran, starts nothing.
        $r = Invoke-RestartCanvasSandbox 'restart-finished' -StoppedRunningService -ElevatedStepRan -CopyStarted
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "the service is not started: $($r.Out)"
    }
    Test-Case 'a run that stopped nothing gets no note: the not-stopped exit comes before the script is looked for' {
        # A wizard Cancel ends Setup before PrepareToInstall extracts restart-canvas.ps1, so the
        # script is missing then. "Missing" must not be read as "could not start": when this run
        # stopped no running service, RestartCanvasRgb leaves before it looks for the script (#65).
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        $iNotStopped = $restart.IndexOf('if not (FStoppedRunningService or IsServiceUpdateRun or FCopyStarted) then Exit')
        $iExists = $restart.IndexOf('FileExists')
        Assert-True ($iNotStopped -gt 0) "the not-stopped exit is there: $restart"
        Assert-True ($iExists -gt 0) 'the script is looked for'
        Assert-True ($iNotStopped -lt $iExists) 'the not-stopped exit comes before the script is looked for'
        # What that exit returns is the "nothing to start" result (3), and the caller writes a note
        # for 1 and 2 only.
        $beforeExit = $restart.Substring(0, $iNotStopped)
        Assert-True ($beforeExit -match 'Result := 3;\s*$') "the result at the exit is 3: [$beforeExit]"
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True (Test-IssNoteOnlyForCodes12 $deinit) 'a note for exactly 1 and 2, never for 3'
        # The decision for "not stopped" is the same whatever else is true, and the script gives it
        # the exit code that carries no note.
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $false -ElevatedStepRan $true -CopyStarted $true) 'not-stopped'
        $r = Invoke-RestartCanvasSandbox 'restart-cancel'
        Assert-Equal $r.Code 3 "no note is written for a run that stopped nothing: $($r.Out)"
    }
    Test-Case 'an update cancelled before the stop starts nothing and says nothing: the flag is false, the helper leaves early, no note' {
        # A cancel before the stop: Setup reaches DeinitializeSetup with Ok = False, but the
        # first step never ran, so FStoppedRunningService was never set.
        # 1. the flag is set in one place only, from the note the first step wrote, in
        #    PrepareToInstall and only after the first step ran.
        $prep = Get-IssFunction 'function PrepareToInstall'
        Assert-Equal (@([regex]::Matches($prep, 'FStoppedRunningService :=')).Count) 1 'the flag is set in one place only'
        Assert-True ($prep -match 'FStoppedRunningService := StoppedRunningService\(\)') 'the flag comes from the note'
        $stopAt = $prep.IndexOf('\stop-canvas.ps1'')')
        $flagAt = $prep.IndexOf('FStoppedRunningService :=')
        Assert-True ($stopAt -gt 0) 'the first step is run in PrepareToInstall'
        Assert-True ($stopAt -lt $flagAt) 'the flag is read after the first step ran'
        $all = Remove-IssComments $issText
        Assert-Equal (@([regex]::Matches($all, 'FStoppedRunningService :=')).Count) 1 'nothing else sets the flag, so it is false before the stop'
        # 2. the note is written only when a running service was stopped.
        $stop = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\stop-canvas.ps1'))
        Assert-True ($stop -match 'if \(\$stopState\.ServiceWasRunning\)') 'the note is written only when a running service was stopped'
        # 3. with the flag false the helper leaves before it looks for the script (no start, no
        #    note), and DeinitializeSetup writes a note for the codes 1 and 2 only.
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        Assert-True ($restart.IndexOf('if not (FStoppedRunningService or IsServiceUpdateRun or FCopyStarted) then Exit') -gt 0) 'the helper leaves early'
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True (Test-IssNoteOnlyForCodes12 $deinit) 'a note for exactly 1 and 2, never for code 3'
        # 4. the decision and the script, for the facts of that cancel (nothing stopped).
        Assert-Equal (Get-InstallRestartDecision) 'not-stopped'
        $r = Invoke-RestartCanvasSandbox 'restart-g'
        Assert-Equal $r.Code 3 "there was nothing to start: $($r.Out)"
        Assert-Equal (@([regex]::Matches($r.Out, 'CALL Start-Service')).Count) 0 "the service is not started: $($r.Out)"
        Assert-True ($r.Log -match 'did not stop canvas-rgb') "it says why: $($r.Log)"
    }
    Test-Case 'a note for any positive restart code, code 3 included, fails the note guard' {
        # The old check only asserted the absence of the strings 'RestartCode = 3' and
        # 'RestartCode <> 0'. A single comparand-agnostic branch - `if RestartCode > 0 then
        # Note := ...` - contains neither string, so it passed that check while writing a note
        # for code 3, which is supposed to be silent (#77). The new check reads the comparisons
        # and must refuse this shape.
        $deinit = Get-IssFunction 'procedure DeinitializeSetup'
        Assert-True (Test-IssNoteOnlyForCodes12 $deinit) 'the real notes are for exactly 1 and 2'
        $mutant = $deinit -replace 'RestartCode = 2', 'RestartCode > 0' -replace 'RestartCode = 1', 'RestartCode > 0'
        Assert-True ($mutant -match 'RestartCode > 0') 'the mutant was built'
        Assert-True ($mutant -notmatch 'RestartCode = 3' -and $mutant -notmatch 'RestartCode <> 0') 'the old string-absence check would have passed it'
        Assert-True (-not (Test-IssNoteOnlyForCodes12 $mutant)) 'the note guard rejects a note for code 3'
    }
    Test-Case 'an elevated step that could not be launched is not counted as run, so the restart still decides' {
        # The flag says the step started. Set before the launch it would also say so when the
        # launch failed, the decision would be "already-handled", and nothing would start the
        # service while the message says canvas-rgb may not be running (#65).
        $body = Get-IssFunction 'procedure CurStepChanged'
        Assert-Equal (@([regex]::Matches($body, 'FElevatedStepRan := True')).Count) 1 'the flag is set in one place'
        $iRun = $body.IndexOf('RunPs(ExpandConstant(''{app}\installer\setup-elevated.ps1'')')
        $iFlag = $body.IndexOf('FElevatedStepRan := True')
        Assert-True ($iRun -gt 0 -and $iFlag -gt $iRun) "the flag is set after the launch, not before it: run at $iRun, flag at $iFlag"
        Assert-True ((Get-GuardedStatement $body 'if Ran') -match 'FElevatedStepRan := True') 'and only when the launch worked'
        # Through the decision: a launch that failed leaves the flag false, so the restart is not
        # skipped as already handled.
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $true -ElevatedStepRan $false) 'restart'
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $true -ElevatedStepRan $false -CopyStarted $true) 'leave-stopped'
        # A launch that worked and then failed is handled by the step itself.
        Assert-Equal (Get-InstallRestartDecision -StoppedRunningService $true -ElevatedStepRan $true -CopyStarted $true) 'already-handled'
    }
    Test-Case 'the installer knows when the copy of the files started' {
        $body = Get-IssFunction 'procedure CurStepChanged'
        Assert-True ($body -match 'if CurStep = ssInstall then') 'the copy step is noticed'
        Assert-True ($body -match 'FCopyStarted := True') 'the flag is set there'
        $iCopy = $body.IndexOf('FCopyStarted := True')
        $iElevated = $body.IndexOf('FElevatedStepRan := True')
        Assert-True ($iCopy -gt 0 -and $iElevated -gt $iCopy) 'the copy starts before the machine-wide step'
        # And the flag is handed to the script that decides.
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        Assert-True ($restart -match '\s-CopyStarted') 'the copy flag is passed on'
        Assert-True ($restart -match '\s-StoppedRunningService') 'the stopped flag is passed on'
        Assert-True ($restart -match '\s-ElevatedStepRan') 'the elevated flag is passed on'
    }
    Test-Case 'the elevated step says that it ran, so the service is not started a second time' {
        # The flag is set once the step was launched (see the test about a launch that fails): after
        # the launch, so a step that ran and failed starts the service itself and the restart in
        # DeinitializeSetup does not start it a second time.
        $body = Get-IssFunction 'procedure CurStepChanged'
        Assert-True ($body -match 'FElevatedStepRan := True') 'the flag is set'
        Assert-True ($body.IndexOf('setup-elevated.ps1') -lt $body.IndexOf('FElevatedStepRan := True')) 'the flag is set once the elevated step was launched'
        $restart = Get-IssFunction 'function RestartCanvasRgb'
        Assert-True ($restart -match 'if FElevatedStepRan then Args := Args \+ '' -ElevatedStepRan''') 'the flag is handed to the restart'
    }
    Test-Case 'the installer starts canvas-rgb again only when this run stopped a running service' {
        $body = Get-IssFunction 'function PrepareToInstall'
        # The flag comes from the note the first step wrote, and from nowhere else.
        Assert-True ($body -match 'FStoppedRunningService := StoppedRunningService\(\)') 'the flag comes from the note'
        Assert-Equal (@([regex]::Matches($body, 'FStoppedRunningService :=')).Count) 1 'the flag is set in one place only'
        # The first step writes that note only when it stopped a running service.
        $stop = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\stop-canvas.ps1'))
        Assert-True ($stop -match 'if \(\$stopState\.ServiceWasRunning\)') 'the note is written only when a running service was stopped'
        # A service that was stopped on purpose is not started again: the note says nothing.
        $r = Invoke-StopCanvasSandbox 'svc4' -ServiceStatus 'Stopped'
        Assert-Equal $r.Code 1 "the update refuses: $($r.Out)"
        Assert-True ($r.Out -notmatch 'CALL Start-Service') "the service is not started again: $($r.Out)"
    }
    Test-Case 'the note that carries the stopped service across is checked and read back' {
        $lib = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\lib.ps1'))
        $m = [regex]::Match($lib, '(?s)function Set-StoppedServiceMarker.*?\r?\n\}')
        Assert-True $m.Success 'the function is there'
        $iCheck = $m.Value.IndexOf('Assert-MachineHomeSafe')
        $iWrite = $m.Value.IndexOf('WriteAllText')
        Assert-True ($iCheck -gt 0 -and $iWrite -gt $iCheck) 'the machine home is checked before the note is written'
        # And the note is read back: a note that cannot be read is a note the next step cannot use.
        $stop = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\stop-canvas.ps1'))
        Assert-True ($stop -match 'Test-StoppedServiceMarker') 'the first step reads the note back'
        $r = Invoke-StopCanvasSandbox 'svc5' -ServiceStatus 'Running' -NoOpenRgb -MarkerUnreadable
        Assert-Equal $r.Code 1 "the update stops: $($r.Out)"
        Assert-True ($r.Out -match 'CALL Start-Service') "the service is started again: $($r.Out)"
        Assert-True (Test-Path -LiteralPath $r.Marker) 'the note is there, it just cannot be read'
    }
    Test-Case 'an unsafe machine home stops the update before anything is copied, and the service is started again' {
        $r = Invoke-StopCanvasSandbox 'svc6' -ServiceStatus 'Running' -NoOpenRgb -MachineHomeUnsafe
        Assert-Equal $r.Code 1 "the update stops: $($r.Out)"
        Assert-True ($r.Out -match 'CALL Start-Service') "the service is started again: $($r.Out)"
        Assert-True (-not (Test-Path -LiteralPath $r.Marker)) 'no note was written in a folder that is not safe'
        $log = if (Test-Path -LiteralPath $r.Log) { Get-Content -LiteralPath $r.Log -Raw } else { '' }
        Assert-True ($log -match 'junction or symbolic link') "the reason is in the log: $log"
    }
    Test-Case 'a refusal at step 1 says what it knows about canvas-rgb, and nothing more' {
        $install = Join-Path $dir 'inno4'
        function Get-OpenRgbProcessList { @([pscustomobject]@{ Id = 9501; Path = '' }) }
        function Get-Service { param([string]$Name) $s = New-FakeService; $s.Status = 'Stopped'; $s }
        # The Inno installer's first step stopped a running service before it copied the files: the
        # refusal says so, because that is what the note says.
        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install -CopiedNote 'The new program files are already in place' -StoppedRunningService | Out-Null } catch { $threw = $true; $why = $_.Exception.Message }
        Assert-True $threw 'the update refuses'
        Assert-True ($why -match 'canvas-rgb was stopped for the update') "it says canvas-rgb was stopped for the update: $why"
        # Without the note this run stopped nothing. It does not say that canvas-rgb is not running:
        # only that this update did not stop it.
        $threw = $false
        try { Stop-CanvasRgbRunning -InstallDir $install -CopiedNote 'The new program files are already in place' | Out-Null } catch { $threw = $true; $why2 = $_.Exception.Message }
        Assert-True $threw 'the update refuses'
        Assert-True ($why2 -match 'this update did not stop canvas-rgb') "it says what it knows: $why2"
        Assert-True ($why2 -notmatch 'canvas-rgb was not running') "it must not claim that canvas-rgb is not running: $why2"
    }

    # ---- the log the person reads ----
    Test-Case 'the setup log is UTF-8 without a BOM, and reads back as UTF-8' {
        $log = Join-Path $dir 'setup.log'
        # The degree sign is written as its code point: this file stays pure ASCII, so it reads
        # the same in every PowerShell.
        $degree = [char]0x00B0
        Write-Step "the fans are at 60 $degree" $log
        Write-Step 'and the first line' $log
        $bytes = [System.IO.File]::ReadAllBytes($log)
        Assert-True ($bytes.Length -gt 3) 'the log has something in it'
        Assert-True (-not ($bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF)) 'no BOM at the start'
        $text = Get-Content -LiteralPath $log -Encoding UTF8 -Raw
        Assert-True ($text -match ('60 ' + $degree)) 'the accent survives'
        Assert-True ($text -match 'and the first line') 'both lines are there'
    }
    Test-Case 'the Inno installer decodes that log as UTF-8' {
        $iss = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss'))
        Assert-True ($iss -match 'Utf8Decode') 'the log is decoded as UTF-8, not as the system code page'
        Assert-True ($iss -match 'Result\[1\] = #65279') 'a BOM, if one is there, is dropped'
    }
    # A-023: the zip path crosses from fetch-openrgb.ps1 to the Inno installer as UTF-8 without a
    # BOM. Folder names here are built from code points so this file stays pure ASCII.
    Test-Case 'the zip path file survives accented and Japanese folder names (A-023)' {
        $box = Join-Path $dir 'fetch-box'
        New-Item -ItemType Directory -Path $box -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\fetch-openrgb.ps1') -Destination $box
        [System.IO.File]::WriteAllText((Join-Path $box 'lib.ps1'), @'
function Get-CanvasConst { return @{} }
function Test-OpenRgbLock { param([string]$Path) return @{ Ok = $true; Message = ''; Url = ''; File = 'openrgb.zip'; Sha256 = '' } }
function Get-VerifiedOpenRgbZip { param($Lock, [string]$OutDir) return (Join-Path $OutDir 'openrgb.zip') }
function Get-FileSha256Hex { param([string]$Path) return 'fake' }
function Invoke-DownloadTries { param([scriptblock]$Action, [string]$LogFile) return (& $Action) }
'@)
        foreach ($n in @('plain', ('Jos' + [char]0x00E9), ([string][char]0x65E5 + [char]0x672C + [char]0x8A9E))) {
            $sub = Join-Path $dir $n
            New-Item -ItemType Directory -Path $sub -Force | Out-Null
            $out = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $box 'fetch-openrgb.ps1') -OutDir $sub 2>&1 | Out-String
            Assert-True ($LASTEXITCODE -eq 0) "fetch-openrgb.ps1 ran: $out"
            $bytes = [System.IO.File]::ReadAllBytes((Join-Path $sub 'zip-path.txt'))
            Assert-Equal ([System.Text.Encoding]::UTF8.GetString($bytes)) (Join-Path $sub 'openrgb.zip') "the path under $n, with no BOM before it"
        }
    }
    Test-Case 'the Inno installer reads the zip path back as UTF-8 (A-023)' {
        $iss = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss'))
        Assert-True ($iss -match 'Utf8Decode\(FOpenRgbZip\)') 'the zip path is decoded as UTF-8'
        Assert-True ($iss -notmatch 'String\(FOpenRgbZip\)') 'reading it as the system code page corrupts non-ASCII names'
    }
} finally {
    # Only the fake OpenRGBs of this test, never one of the owner's own.
    foreach ($f in $script:fakes) { try { if (-not $f.HasExited) { $f.Kill() } } catch { } }
    Get-CimInstance Win32_Process -Filter "Name='OpenRGB.exe'" -ErrorAction SilentlyContinue | Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase)
    } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
}

Complete-Tests 'OpenRgbInstall'
