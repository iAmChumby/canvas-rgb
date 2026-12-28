$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')
. (Join-Path $PSScriptRoot '_wrapper.ps1')

$refusal = "OpenRGB hash not recorded yet: run installer/pin-openrgb.ps1 once, then review the hash it records"
$okLock = @{ Ok = $true; Message = ''; Url = 'https://example.invalid/OpenRGB.zip'; File = 'OpenRGB.zip'; Sha256 = ('b' * 64) }
$badLock = @{ Ok = $false; Message = $refusal; Url = 'UNSET'; File = 'OpenRGB.zip'; Sha256 = 'UNSET' }
$found = Find-SignalRgbAutostart -RunValues @{ SignalRgb = '"C:\V\SignalRgbLauncher.exe" --silent' } -StartupFiles @('C:\Fake\Startup\SignalRgb.lnk') -ServiceStartType 'Automatic' -ServiceName 'SignalRgb.Service'

function New-Env([hashtable]$Over) {
    $e = @{
        InstallDir = 'C:\Fake\Program Files\canvas-rgb'; ProgramDataDir = 'C:\Fake\ProgramData\canvas-rgb'
        AppDataDir = 'C:\Fake\AppData\canvas-rgb'; RepoRoot = 'C:\Fake\repo'; SignalRgb = 'N'; Found = $found
        Lock = $okLock; PawnIoInstaller = ''; FreeGb = 200; WhatIf = $true
    }
    foreach ($k in $Over.Keys) { $e[$k] = $Over[$k] }
    return $e
}

Test-Case 'setup plan lists every stage, the UAC child and the SDDL' {
    $t = (Get-SetupPlan -E (New-Env @{})) -join "`n"
    foreach ($needle in 'cargo build --release -p canvas-daemon -p canvas-svc -p canvas-rgb-tray',
                        'npm --prefix app/web run build', 'ONE UAC prompt', 'setup-elevated.ps1',
                        'O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)',
                        'start= auto', 'reset= 86400 actions= restart/5000/restart/5000/restart/60000', 'failureflag',
                        'canvas-rgbd', 'HKCU Run', 'api-token', 'only if missing', 'bin to the user PATH') {
        Assert-True $t.Contains($needle) "plan lacks [$needle]"
    }
}

Test-Case 'setup plan with N leaves SignalRGB alone' {
    $t = (Get-SetupPlan -E (New-Env @{ SignalRgb = 'N' })) -join "`n"
    Assert-True $t.Contains('SignalRGB service left as is')
    Assert-True (-not $t.Contains('Startup shortcut to move aside'))
}

Test-Case 'setup plan with Y names the Run value, the shortcut and the restore records' {
    $t = (Get-SetupPlan -E (New-Env @{ SignalRgb = 'Y' })) -join "`n"
    Assert-True $t.Contains('HKCU Run value to remove: SignalRgb')
    Assert-True $t.Contains('C:\Fake\Startup\SignalRgb.lnk')
    Assert-True $t.Contains('set SignalRgb.Service StartType Disabled')
    Assert-True $t.Contains('signalrgb-restore.json')
}

Test-Case 'setup plan prints the would-refuse line with the exact message for an UNSET lock' {
    $t = (Get-SetupPlan -E (New-Env @{ Lock = $badLock })) -join "`n"
    Assert-True $t.Contains('would refuse')
    Assert-True $t.Contains($refusal)
    Assert-True $t.Contains('ONE UAC prompt') 'the rest of the plan must still print'
}

Test-Case 'setup plan says PawnIO is skipped without a path, and runs it with one' {
    Assert-True ((Get-SetupPlan -E (New-Env @{})) -join "`n").Contains('skipped with a clear message')
    Assert-True ((Get-SetupPlan -E (New-Env @{ PawnIoInstaller = 'C:\dl\PawnIO_setup.exe' })) -join "`n").Contains('C:\dl\PawnIO_setup.exe')
}

Test-Case 'setup plan flags low disk space' {
    Assert-True ((Get-SetupPlan -E (New-Env @{ FreeGb = 30 })) -join "`n").Contains('would stop')
}

Test-Case 'uninstall plan hands the fans back to BIOS (stop service, then --restore-bios) before it deletes anything' {
    $lines = Get-UninstallPlan -E @{
        InstallDir = 'C:\Fake\PF\canvas-rgb'; ProgramDataDir = 'C:\Fake\PD\canvas-rgb'; AppDataDir = 'C:\Fake\AD\canvas-rgb'
        PurgeConfig = $false; ServiceExists = $true; MachineRestore = $null; UserRestore = $null
    }
    $t = $lines -join "`n"
    $iStop = $t.IndexOf('stop service'); $iBios = $t.IndexOf('--restore-bios'); $iDel = $t.IndexOf('delete service')
    Assert-True ($iStop -ge 0 -and $iBios -gt $iStop -and $iDel -gt $iBios) 'service stop, then restore-bios, then service delete'
    Assert-True $t.Contains('report its exit code')
    Assert-True $t.Contains('keep C:\Fake\AD\canvas-rgb')
}

Test-Case 'uninstall plan restores SignalRGB from both records and honours -PurgeConfig' {
    $m = [pscustomobject]@{ service = [pscustomobject]@{ name = 'SignalRgb.Service'; startType = 'Automatic' } }
    $u = [pscustomobject]@{
        runValues = @([pscustomobject]@{ name = 'SignalRgb'; data = 'x.exe' })
        startupShortcuts = @([pscustomobject]@{ originalPath = 'C:\S\SignalRgb.lnk'; backupPath = 'C:\B\SignalRgb.lnk' })
    }
    $t = (Get-UninstallPlan -E @{
        InstallDir = 'C:\I'; ProgramDataDir = 'C:\P'; AppDataDir = 'C:\A'; PurgeConfig = $true
        ServiceExists = $false; MachineRestore = $m; UserRestore = $u }) -join "`n"
    Assert-True $t.Contains('restore SignalRgb.Service StartType to Automatic')
    Assert-True $t.Contains('restore HKCU Run value SignalRgb')
    Assert-True $t.Contains('restore Startup shortcut C:\S\SignalRgb.lnk')
    Assert-True $t.Contains('delete C:\A (-PurgeConfig)')
    Assert-True $t.Contains('not installed: skipped')
}

# --- script-level -WhatIf in a child process with the user/machine folders redirected to temp.
$fake = New-TestDir
try {
    $fakePd = Join-Path $fake 'ProgramData'; $fakeAd = Join-Path $fake 'AppData'
    New-Item -ItemType Directory -Path $fakePd, $fakeAd | Out-Null
    $runChild = {
        param($Script)
        $cmd = '$env:ProgramData=''{0}''; $env:APPDATA=''{1}''; & ''{2}'' -WhatIf; exit $LASTEXITCODE' -f $fakePd, $fakeAd, $Script
        $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
        return @{ Out = $out; Code = $LASTEXITCODE }
    }

    # --- the wrappers pass their arguments through (#82). Both are read before either is run:
    # uninstall.ps1 decides it is a dry run from -WhatIf alone, so a wrapper that lost %* would run
    # a REAL uninstall here, and a setup.cmd that lost it would run a real setup.
    $wrapperProblems = @{
        'setup.cmd'     = @(Get-CmdWrapperProblems (Join-Path $PSScriptRoot '..\setup.cmd'))
        'uninstall.cmd' = @(Get-CmdWrapperProblems (Join-Path $PSScriptRoot '..\uninstall.cmd'))
    }
    Test-Case 'setup.cmd and uninstall.cmd pass their arguments through (%*) to the script they run' {
        foreach ($name in 'setup.cmd', 'uninstall.cmd') {
            Assert-Equal @($wrapperProblems[$name] | ForEach-Object { "$name : $_" }) @() "$name "
        }
    }

    # The check itself, on wrappers written here and only read, never run: each shape below would
    # lose -WhatIf (or run another script) while still containing %* somewhere on the line.
    Test-Case 'the wrapper check refuses every shape that could lose the arguments or run another script' {
        $probeDir = Join-Path $fake 'probe'
        New-Item -ItemType Directory -Path $probeDir -Force | Out-Null
        $probe = Join-Path $probeDir 'uninstall.cmd'
        $good = 'powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0uninstall.ps1" %*'
        Set-Content -LiteralPath $probe -Value @('@echo off', $good, 'exit /b %ERRORLEVEL%')
        Assert-Equal @(Get-CmdWrapperProblems $probe) @() 'the real shape passes'
        $bad = @(
            'powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0uninstall.ps1"',
            'set "X=%*" & powershell -NoProfile -File "%~dp0uninstall.ps1"',
            'powershell -NoProfile -File "%~dp0uninstall.ps1" & rem %*',
            'powershell -NoProfile -File "%~dp0other.ps1" %*',
            'powershell -NoProfile -File "%~dp0uninstall.ps1" %* | more'
        )
        foreach ($line in $bad) {
            Set-Content -LiteralPath $probe -Value @('@echo off', $line)
            Assert-True (@(Get-CmdWrapperProblems $probe).Count -gt 0) "accepted: $line"
        }
        Set-Content -LiteralPath $probe -Value @('@echo off', $good, $good)
        Assert-True (@(Get-CmdWrapperProblems $probe).Count -gt 0) 'accepted two launches'
        Remove-Item -LiteralPath $probeDir -Recurse -Force
    }

    Test-Case 'setup.ps1 -WhatIf exits 0, prints the pinned lock and the plan, and writes nothing' {
        $r = & $runChild (Join-Path $PSScriptRoot '..\setup.ps1')
        Assert-Equal $r.Code 0
        Assert-True $r.Out.Contains('OpenRGB lock ok') 'pinned-lock line missing'
        Assert-True $r.Out.Contains('WhatIf: nothing was changed')
        Assert-Equal @(Get-ChildItem -LiteralPath $fake -Recurse -Force).Count 2 'only the two empty folders may exist'
    }

    # The page and the README show `installer\setup.cmd`, not a PowerShell command line (#79): the
    # wrapper must run the same plan, pass its arguments through and return the script's exit code.
    # The live run is behind the static check above: a wrapper that dropped %* is not run at all.
    if ($wrapperProblems['setup.cmd'].Count -gt 0) {
        Skip-Case 'setup.cmd -WhatIf runs setup.ps1 -WhatIf: exits 0, prints the plan, writes nothing' `
            ('the static wrapper check failed, so the wrapper was not run: ' + ($wrapperProblems['setup.cmd'] -join '; '))
    } else {
        Test-Case 'setup.cmd -WhatIf runs setup.ps1 -WhatIf: exits 0, prints the plan, writes nothing' {
            $cmdFile = Join-Path $PSScriptRoot '..\setup.cmd'
            $line = 'set "ProgramData={0}" && set "APPDATA={1}" && "{2}" -WhatIf' -f $fakePd, $fakeAd, $cmdFile
            $out = & cmd.exe /d /c $line 2>&1 | Out-String
            Assert-Equal $LASTEXITCODE 0 $out
            Assert-True $out.Contains('OpenRGB lock ok') "the wrapper ran setup.ps1: $out"
            Assert-True $out.Contains('WhatIf: nothing was changed') $out
            Assert-Equal @(Get-ChildItem -LiteralPath $fake -Recurse -Force).Count 2 'only the two empty folders may exist'
        }
    }

    Test-Case 'uninstall.ps1 -WhatIf exits 0 and writes nothing' {
        $r = & $runChild (Join-Path $PSScriptRoot '..\uninstall.ps1')
        Assert-Equal $r.Code 0
        Assert-True $r.Out.Contains('--restore-bios')
        Assert-True $r.Out.Contains('WhatIf: nothing was changed')
        Assert-Equal @(Get-ChildItem -LiteralPath $fake -Recurse -Force).Count 2 'only the two empty folders may exist'
    }

    # The uninstall wrapper gets the same check setup.cmd has (#82): a wrapper that stopped passing
    # its arguments through, or that hid the plan, would leave the page telling people about a
    # command that no longer does what uninstall.ps1 does. The live run is behind the static check
    # above: this is the case that would run a REAL uninstall if %* were dropped.
    if ($wrapperProblems['uninstall.cmd'].Count -gt 0) {
        Skip-Case 'uninstall.cmd -WhatIf runs uninstall.ps1 -WhatIf: exits 0, prints the plan, writes nothing' `
            ('the static wrapper check failed, so the wrapper was not run: ' + ($wrapperProblems['uninstall.cmd'] -join '; '))
    } else {
        Test-Case 'uninstall.cmd -WhatIf runs uninstall.ps1 -WhatIf: exits 0, prints the plan, writes nothing' {
            $cmdFile = Join-Path $PSScriptRoot '..\uninstall.cmd'
            $line = 'set "ProgramData={0}" && set "APPDATA={1}" && "{2}" -WhatIf' -f $fakePd, $fakeAd, $cmdFile
            $out = & cmd.exe /d /c $line 2>&1 | Out-String
            Assert-Equal $LASTEXITCODE 0 $out
            Assert-True $out.Contains('--restore-bios') "the wrapper ran uninstall.ps1: $out"
            Assert-True $out.Contains('WhatIf: nothing was changed') $out
            Assert-Equal @(Get-ChildItem -LiteralPath $fake -Recurse -Force).Count 2 'only the two empty folders may exist'
        }
    }
} finally { Remove-Item -LiteralPath $fake -Recurse -Force -ErrorAction SilentlyContinue }

# ---- #1097: Windows 10 is refused, with words, and nothing is changed ----
$win11 = 'canvas-rgb needs Windows 11. This PC runs an older version of Windows, so nothing was installed or changed.'

Test-Case 'a Windows build below 22000 is refused with the Windows 11 sentence' {
    foreach ($b in 19045, 21999) { Assert-Equal (Get-WindowsVersionRefusal -Build $b) $win11 "build $b" }
}

Test-Case 'Windows 11 builds are not refused' {
    foreach ($b in 22000, 26300) { Assert-True ($null -eq (Get-WindowsVersionRefusal -Build $b)) "build $b" }
}

Test-Case 'preflight on Windows 10 stops with the sentence in its log (the text a silent update reports)' {
    $d = New-TestDir
    try {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\preflight.ps1'), (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $d
        Add-Content -LiteralPath (Join-Path $d 'lib.ps1') -Value @'
function Test-IsAdmin { return $true }
function Get-WindowsBuild { return 19045 }
function Assert-MachineHomeSafe { param($Path) }
function Test-OpenRgbLock { param($Path) @{ Ok = $true } }
'@
        $log = Join-Path $d 'pre.log'
        $cmd = '$env:ProgramData=''{0}''; & ''{1}'' -ServiceUpdate -LogFile ''{2}''; exit $LASTEXITCODE' -f $d, (Join-Path $d 'preflight.ps1'), $log
        $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
        Assert-Equal $LASTEXITCODE 1 $out
        Assert-True ([System.IO.File]::ReadAllText($log).Contains($win11)) $out
    } finally { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
}

Test-Case 'iss: a hand-run setup on Windows 10 stops before the wizard; an update run never shows a box here' {
    $f = Get-IssFunction 'function InitializeSetup'
    Assert-True ($f -match 'GetWindowsVersionEx\(') 'reads the Windows version'
    Assert-True ($f -match '\(Version\.Build < 22000\) and \(not IsUpdateRun\) and \(not IsServiceUpdateRun\)') "guard: $f"
    $g = Get-GuardedStatement $f 'if (Version.Build < 22000)'
    Assert-True ($g -match 'SuppressibleMsgBox' -and $g -match 'Result := False') "refuses: $g"
    Assert-True ($f.Contains("'$win11'")) 'the same sentence as preflight.ps1'
}

# ---- #1098: the Visual C++ runtime is there after setup ----
function New-VcDir([string[]]$Dlls) {
    $d = New-TestDir
    foreach ($f in $Dlls) { Set-Content -LiteralPath (Join-Path $d $f) -Value 'x' }
    return $d
}

Test-Case 'the runtime is present only with all six files; a partial or older one is not' {
    $all = 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll', 'msvcp140_codecvt_ids.dll'
    $d = New-VcDir $all
    try { Assert-True (Test-VcRuntimePresent -SystemDir $d) 'all six' } finally { Remove-Item -LiteralPath $d -Recurse -Force }
    foreach ($gone in $all) {
        $d = New-VcDir @($all | Where-Object { $_ -ne $gone })
        try { Assert-True (-not (Test-VcRuntimePresent -SystemDir $d)) "without $gone" }
        finally { Remove-Item -LiteralPath $d -Recurse -Force }
    }
}

# A minimal 64-bit program file that imports $Import and delay-loads $Delay.
function New-PeFile([string]$Path, [string]$Import, [string]$Delay = '') {
    $b = New-Object byte[] 0x1400
    function Put32([int]$at, [long]$v) { [BitConverter]::GetBytes([uint32]$v).CopyTo($b, $at) }
    function Put16([int]$at, [int]$v) { [BitConverter]::GetBytes([uint16]$v).CopyTo($b, $at) }
    function PutText([int]$at, [string]$s) { [Text.Encoding]::ASCII.GetBytes($s).CopyTo($b, $at) }
    PutText 0 'MZ'; Put32 0x3C 64; PutText 64 'PE'
    Put16 68 0x8664; Put16 70 1; Put16 84 240
    Put16 88 0x20B; Put32 196 16
    Put32 208 0x1000
    Put32 336 0x1000; Put32 340 0x1000; Put32 344 0x1000; Put32 348 0x400
    Put32 (0x400 + 12) 0x1100; PutText 0x500 $Import
    if ($Delay) { Put32 304 0x1200; Put32 0x600 1; Put32 0x604 0x1150; PutText 0x550 $Delay }
    [IO.File]::WriteAllBytes($Path, $b)
}

Test-Case 'a program or OpenRGB file that needs a runtime file the list lacks is named' {
    $d = New-TestDir
    try {
        New-PeFile (Join-Path $d 'ours.exe') 'VCRUNTIME140.dll'
        New-PeFile (Join-Path $d 'Qt6New.dll') 'MSVCP140_atomic_wait.dll' 'CONCRT140.dll'
        Assert-Equal ((Get-PeImports (Join-Path $d 'Qt6New.dll')) -join ',') 'MSVCP140_atomic_wait.dll,CONCRT140.dll'
        $gaps = @(Get-VcRuntimeGaps -Paths $d)
        Assert-Equal $gaps.Count 2 "$gaps"
        Assert-True ("$gaps" -match 'Qt6New\.dll needs MSVCP140_atomic_wait\.dll' -and "$gaps" -match 'CONCRT140\.dll') "$gaps"
        # A file shipped beside the program covers it.
        New-PeFile (Join-Path $d 'concrt140.dll') 'KERNEL32.dll'
        Assert-True (@(Get-VcRuntimeGaps -Paths $d | Where-Object { $_ -match 'CONCRT' }).Count -eq 0) 'shipped beside'
    } finally { Remove-Item -LiteralPath $d -Recurse -Force }
}

Test-Case 'nothing to read is a failure, never a pass, and the installer build asks' {
    $d = New-TestDir
    try { Assert-True (@(Get-VcRuntimeGaps -Paths $d).Count -eq 1) 'an empty folder' } finally { Remove-Item -LiteralPath $d -Recurse -Force }
    $b = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\..\tools\build-installer.ps1'))
    Assert-True ($b -match 'Get-VerifiedOpenRgbZip[\s\S]*?Get-VcRuntimeGaps -Paths \$payload, \$orgb[\s\S]*?throw[\s\S]*?ISCC') 'programs and OpenRGB, before Setup is packed'
}

Test-Case 'only a validly signed Microsoft installer passes' {
    $ms = 'CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US'
    Assert-True (Test-VcRedistSignature -Status 'Valid' -Subject $ms).Ok
    foreach ($c in @(@('Valid', 'CN=Evil, O=Evil Ltd, C=US'), @('Valid', 'CN=Microsoft Corporation, O=Evil Ltd'), @('NotSigned', ''), @('HashMismatch', $ms))) {
        Assert-True (-not (Test-VcRedistSignature -Status $c[0] -Subject $c[1]).Ok) "$($c[0]) $($c[1])"
    }
}

Test-Case 'exit codes: 0 and 1638 are done, 3010 wants a restart, the rest fail' {
    $got = foreach ($c in 0, 1638, 3010, 1602) { Get-VcRedistOutcome -ExitCode $c }
    Assert-Equal ($got -join ', ') 'ok, ok, reboot, fail'
}

# Runs install-vcredist.ps1 with the download, the signature and the installer replaced: nothing is
# downloaded or run. What happened is written to events.txt.
$vcDlls = 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll', 'msvcp140_codecvt_ids.dll'
function Invoke-VcSandbox([string]$Name, [string]$Signature = 'Valid', [int]$RunCode = 0, [switch]$Present, [switch]$NoDownload, [int]$BadTries = 0, [switch]$TimesOut, [string]$StillMissing = '') {
    $d = New-TestDir
    $installs = @($vcDlls | Where-Object { $_ -ne $StillMissing }) -join "','"
    $sys = Join-Path $d 'System32'; New-Item -ItemType Directory -Path $sys | Out-Null
    if ($Present) { foreach ($f in $vcDlls) { Set-Content -LiteralPath (Join-Path $sys $f) -Value 'x' } }
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\install-vcredist.ps1'), (Join-Path $PSScriptRoot '..\lib.ps1') -Destination $d
    Add-Content -LiteralPath (Join-Path $d 'lib.ps1') -Value @"
function Get-SystemDir { '$sys' }
`$script:DownloadWaits = @(0, 0)
function Get-VcRedistDownload { param([string]`$Path) Add-Content '$d\events.txt' 'download'; if ($([int][bool]$NoDownload)) { throw 'no network' }; Set-Content -LiteralPath `$Path -Value 'genuine' }
function Get-VcRedistFileSignature { param([string]`$Path) Add-Content '$d\events.txt' "verify `$Path"; `$n = @(Get-Content '$d\events.txt' | Where-Object { `$_ -like 'verify *' }).Count; [pscustomobject]@{ Status = `$(if (`$n -le $BadTries) { 'NotSigned' } else { '$Signature' }); Subject = 'CN=Microsoft Corporation, O=Microsoft Corporation' } }
function Invoke-VcRedist {
    param([string]`$Path)
    Add-Content '$d\events.txt' "run `$Path"
    if ($([int][bool]$TimesOut)) { return `$null }
    try { Set-Content -LiteralPath `$Path -Value 'swapped' -ErrorAction Stop; Add-Content '$d\events.txt' 'swap-worked' } catch { }
    try { Remove-Item -LiteralPath `$Path -Force -ErrorAction Stop; Add-Content '$d\events.txt' 'delete-worked' } catch { }
    if (@(0, 1638, 3010) -contains $RunCode) { foreach (`$f in '$installs') { Set-Content -LiteralPath (Join-Path '$sys' `$f) -Value 'x' } }
    return $RunCode
}
"@
    $log = Join-Path $d 'vc.log'
    $out = & powershell.exe -NoProfile -File (Join-Path $d 'install-vcredist.ps1') -OutDir (Join-Path $d 'dl') -LogFile $log 2>&1 | Out-String
    $r = @{ Code = $LASTEXITCODE; Out = $out; Events = @(if (Test-Path "$d\events.txt") { Get-Content "$d\events.txt" }) }
    Remove-Item -LiteralPath $d -Recurse -Force
    return $r
}

Test-Case 'a PC that has the runtime downloads and runs nothing' {
    $r = Invoke-VcSandbox 'present' -Present
    Assert-Equal $r.Code 0 $r.Out
    Assert-Equal $r.Events.Count 0 ($r.Events -join '; ')
}

Test-Case 'a PC without it runs the very file that was checked, which cannot be swapped meanwhile' {
    $r = Invoke-VcSandbox 'install'
    Assert-Equal $r.Code 0 "$($r.Out) $($r.Events)"
    Assert-Equal (($r.Events | ForEach-Object { ($_ -split ' ')[0] }) -join ',') 'download,verify,run' ($r.Events -join '; ')
    Assert-Equal $r.Events[2].Substring(4) $r.Events[1].Substring(7) 'run the verified path'
}

Test-Case 'a download that is not signed by Microsoft is never run' {
    foreach ($s in 'NotSigned', 'HashMismatch') {
        $r = Invoke-VcSandbox 'bad' -Signature $s
        Assert-Equal $r.Code 20002 $r.Out
        Assert-True (@($r.Events | Where-Object { $_ -like 'run *' }).Count -eq 0) ($r.Events -join '; ')
        Assert-Equal @($r.Events | Where-Object { $_ -eq 'download' }).Count 3 'three tries, then it stops'
        Assert-True ($r.Out -match "the download failed: the file \(\d+ bytes\) was refused and not run: the signature is $s") $r.Out
    }
}

Test-Case 'a download that arrives broken is fetched again, and only the checked file runs (#1170)' {
    $r = Invoke-VcSandbox 'again' -BadTries 2
    Assert-Equal $r.Code 0 "$($r.Out) $($r.Events)"
    Assert-Equal (($r.Events | ForEach-Object { ($_ -split ' ')[0] }) -join ',') 'download,verify,download,verify,download,verify,run' ($r.Events -join '; ')
}

Test-Case 'the OpenRGB download is tried three times, and the setup log says why it failed (#1170)' {
    $d = New-TestDir
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\fetch-openrgb.ps1'), (Join-Path $PSScriptRoot '..\lib.ps1'), (Join-Path $PSScriptRoot '..\openrgb.lock.json') -Destination $d
    Add-Content -LiteralPath (Join-Path $d 'lib.ps1') -Value @"
`$script:DownloadWaits = @(0, 0)
function Invoke-WebRequest { param([string]`$Uri, [string]`$OutFile, [switch]`$UseBasicParsing) Add-Content '$d\events.txt' 'download'; Set-Content -LiteralPath `$OutFile -Value 'half a file' }
"@
    $out = & powershell.exe -NoProfile -File (Join-Path $d 'fetch-openrgb.ps1') -OutDir (Join-Path $d 'dl') -LogFile (Join-Path $d 'p.log') 2>&1 | Out-String
    Assert-Equal $LASTEXITCODE 1 $out
    Assert-Equal @(Get-Content (Join-Path $d 'events.txt')).Count 3 'three tries'
    Assert-True ((Get-Content -LiteralPath (Join-Path $d 'p.log') -Raw) -match 'FAILED: the OpenRGB download: OpenRGB SHA-256 mismatch') 'the cause is in the log'
    Assert-Equal @(Get-ChildItem (Join-Path $d 'dl') -File).Count 0 'the refused file is gone'
    Remove-Item -LiteralPath $d -Recurse -Force
}

Test-Case 'iss: the OpenRGB download writes to the setup log (#1170)' {
    Assert-True ((Get-IssFunction 'function PrepareToInstall') -match "fetch-openrgb\.ps1'\), '-OutDir ""' \+ Dl \+ '"" -LogFile ""' \+ Log") 'the log is handed over'
}

Test-Case 'no network, a failed installer and a restart request each come back as their own exit code' {
    Assert-Equal (Invoke-VcSandbox 'net' -NoDownload).Code 20001
    Assert-Equal (Invoke-VcSandbox 'slow' -TimesOut).Code 20003
    Assert-Equal (Invoke-VcSandbox 'busy' -RunCode 1618).Code 1618
    Assert-Equal (Invoke-VcSandbox 'cancel' -RunCode 1602).Code 1602
    Assert-Equal (Invoke-VcSandbox 'newer' -RunCode 1638).Code 0
    Assert-Equal (Invoke-VcSandbox 'boot' -RunCode 3010).Code 3010
}

Test-Case 'iss: the runtime is installed before anything is stopped, and a failure says nothing was changed' {
    $p = Get-IssFunction 'function PrepareToInstall'
    $at = $p.IndexOf('install-vcredist.ps1''), ')
    Assert-True ($at -gt 0 -and $at -lt $p.IndexOf('stop-canvas.ps1''), ')) 'before the stop step'
    Assert-True ($p.Contains('PrepFail(VcRuntimeFailure(Code))')) 'the words come from the cause'
    Assert-True ($p -match 'Code = 3010[\s\S]*?FRestartNeeded := True') '3010 is remembered, not a failure'
    Assert-True ((Get-IssFunction 'procedure CurPageChanged').Contains('Restart your PC to finish setting up canvas-rgb.')) 'the finish page says so'
    $iss = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\inno\canvas-rgb.iss') -Raw
    Assert-True ($iss -match 'installer\\install-vcredist\.ps1";\s+DestDir: "\{tmp\}"; Flags: dontcopy') 'in [Files]'
    Assert-True ([IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\..\tools\build-installer.ps1')).Contains("'install-vcredist.ps1'")) 'in the payload'
}

# The sentence the .iss shows for a code: the branch of VcRuntimeFailure that covers it, with the
# Pascal string pieces joined.
function Get-VcWords([int]$Code) {
    $f = Get-IssFunction 'function VcRuntimeFailure'
    $head = [regex]::Match($f, "(?s)Lead := ('(?:[^']|'')*')").Groups[1].Value
    $pick = if (20001, 20002, 20003, 20004, 1618 -contains $Code) { "if Code = $Code\s+then" } else { 'else(?=\s+Result :=)' }
    $m = [regex]::Match($f, "(?s)$pick\s+Result := Lead \+ ((?:'(?:[^']|'')*'|IntToStr\(Code\)|\s|\+)+)")
    Assert-True $m.Success "no branch for $Code in $f"
    $tail = ([regex]::Matches($m.Groups[1].Value, "'((?:[^']|'')*)'|IntToStr\(Code\)") | ForEach-Object { if ($_.Value -like 'IntToStr*') { "$Code" } else { $_.Groups[1].Value } }) -join ''
    return (($head.Trim("'") + $tail) -replace "''", "'")
}

Test-Case 'each cause gets its own true words; only a failed download speaks of the internet' {
    $slow = Get-VcWords 20003
    Assert-True ($slow -match 'did not finish in 15 minutes and may still be running' -and $slow -match 'Wait for it.*restart your PC if needed.*run setup again') $slow
    Assert-True ($slow -notmatch 'not installed or changed') "it may still be installing: $slow"
    Assert-True ((Get-VcWords 20001) -match 'could not download.*not installed or changed.*internet connection') (Get-VcWords 20001)
    Assert-True ((Get-VcWords 20002) -match 'not signed by Microsoft, so it was not run\. canvas-rgb was not installed or changed') (Get-VcWords 20002)
    Assert-True ((Get-VcWords 1618) -match 'Another installation is running.*Finish it, then run setup again') (Get-VcWords 1618)
    Assert-True ((Get-VcWords 1603) -match '\(code 1603\)') (Get-VcWords 1603)
    foreach ($c in 20002, 20003, 1618, 1603) { Assert-True ((Get-VcWords $c) -notmatch 'internet') "$c blames the connection" }
}

Test-Case 'the installer is left running after 15 minutes, never killed' {
    $lib = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\lib.ps1'))
    $f = [regex]::Match($lib, '(?s)function Invoke-VcRedist \{.*?\r?\n\}').Value
    Assert-True ($f -match 'WaitForExit' -and $f -notmatch 'Kill|Stop-Process') $f
}

Test-Case 'a restart asked for in an update is written to the result and the setup log' {
    $d = Get-IssFunction 'procedure DeinitializeSetup'
    Assert-True ($d -match "if Ok and FRestartNeeded then\s+begin\s+Msg := 'Restart your PC to finish setting up canvas-rgb\.';\s+Log\(Msg\);") $d
    $s = Get-IssFunction 'procedure CurStepChanged'
    Assert-True ($s -match "if FRestartNeeded then Args := 'Restart your PC[^']*';\s+if IsUpdateRun then WriteUpdateResult\(True, Args\)") $s
}

Test-Case 'a publisher name hidden inside another field is refused' {
    foreach ($s in 'CN="Evil, O=Microsoft Corporation, x", O=Evil Ltd', 'CN=Evil, OU="a, O=Microsoft Corporation", O=Evil Ltd',
                   'CN=Microsoft Corporation, OU="a, O=Microsoft Corporation", O=Evil Ltd', 'CN=Evil Ltd, O=Microsoft Corporation',
                   'O=Microsoft Corporation', 'CN="x ""y"", O=Microsoft Corporation", CN=Microsoft Corporation') {
        Assert-True (-not (Test-VcRedistSignature -Status 'Valid' -Subject $s).Ok) "accepted: $s"
    }
    Assert-True (Test-VcRedistSignature -Status 'Valid' -Subject 'CN=Microsoft Corporation, O=Microsoft Corporation, L="Redmond, WA", C=US').Ok
}

Test-Case 'Microsoft''s installer finishing is not enough: the six files must be there after it' {
    foreach ($c in 0, 3010) {
        $r = Invoke-VcSandbox 'partial' -RunCode $c -StillMissing 'msvcp140_2.dll'
        Assert-Equal $r.Code 20004 "after exit $c`: $($r.Out)"
        Assert-True ($r.Out -match 'msvcp140_2\.dll') "the log names it: $($r.Out)"
    }
    Assert-True ((Get-VcWords 20004) -match 'finished, but some of its files are still missing.*not installed or changed.*Restart your PC, then run setup again') (Get-VcWords 20004)
}

Complete-Tests 'Plan'
