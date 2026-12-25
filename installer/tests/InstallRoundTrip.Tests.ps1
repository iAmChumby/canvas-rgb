$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# Issue #951: round-trip tests for SignalRGB detection/prompt (A-172), Startup item matching (A-174),
# re-running install with an existing restore record (A-175), and purging all per-user data (A-180).
# Everything runs on temp folders and in-memory stubs: no real HKCU, Startup, APPDATA, LOCALAPPDATA,
# ProgramData, service, build or elevation.
$instDir = Join-Path $PSScriptRoot '..'
$dir = New-TestDir

function New-Junction([string]$Link, [string]$Target) {
    $o = & cmd.exe /c "mklink /J `"$Link`" `"$Target`"" 2>&1
    if (-not (Test-Path -LiteralPath $Link)) { throw "mklink failed: $o" }
}

function Escape-PsSingle([string]$Value) {
    return $Value.Replace("'", "''")
}

# Creates a sandbox copy of setup.ps1, setup-user.ps1 and uninstall-user.ps1 wired to temp folders
# and an in-memory Run-key hashtable stored in a JSON file so separate child PowerShell processes
# share the exact same fake registry across install -> re-install -> uninstall.
function New-RoundTripSandbox([string]$Name) {
    $root = Join-Path $dir $Name
    $scripts = Join-Path $root 'scripts'
    $inst = Join-Path $root 'install'
    $pd = Join-Path $root 'ProgramData'
    $ad = Join-Path $root 'AppData'
    $lad = Join-Path $root 'LocalAppData'
    $startup = Join-Path $root 'Startup'
    $tmp = Join-Path $root 'Temp'
    $runFile = Join-Path $root 'fake-run.json'
    New-Item -ItemType Directory -Path $scripts, $inst, $pd, $ad, $lad, $startup, $tmp -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $inst 'canvas-rgbd.exe'), 'x')
    [System.IO.File]::WriteAllText($runFile, '{}')

    $lib = Get-Content -LiteralPath (Join-Path $instDir 'lib.ps1') -Raw
    $stubs = @'

$script:FakeRunFile = '__RUNFILE__'
$script:FakeStartup = '__STARTUP__'
function Read-FakeRun {
    $raw = [System.IO.File]::ReadAllText($script:FakeRunFile)
    $obj = ConvertFrom-Json -InputObject $raw
    $h = @{}
    if ($obj) {
        foreach ($p in $obj.PSObject.Properties) { $h[$p.Name] = [string]$p.Value }
    }
    return $h
}
function Write-FakeRun([hashtable]$Table) {
    [System.IO.File]::WriteAllText($script:FakeRunFile, (ConvertTo-Json -InputObject $Table -Depth 4))
}
function Get-ItemProperty {
    param([string]$LiteralPath, [string]$Name, $ErrorAction)
    if ($LiteralPath -notlike 'HKCU:*') { return Microsoft.PowerShell.Management\Get-ItemProperty -LiteralPath $LiteralPath -Name $Name -ErrorAction:$ErrorAction }
    $t = Read-FakeRun
    if ($Name) {
        foreach ($k in $t.Keys) {
            if ($k -ieq $Name) { return [pscustomobject]@{ $k = $t[$k] } }
        }
        return $null
    }
    $props = [ordered]@{}
    foreach ($k in $t.Keys) { $props[$k] = $t[$k] }
    return [pscustomobject]$props
}
function Set-ItemProperty {
    param([string]$LiteralPath, [string]$Name, $Value)
    if ($LiteralPath -notlike 'HKCU:*') { throw "unexpected registry write: $LiteralPath" }
    $t = Read-FakeRun
    $existing = $t.Keys | Where-Object { $_ -ieq $Name } | Select-Object -First 1
    if ($existing) { $t.Remove($existing) }
    $t[$Name] = [string]$Value
    Write-FakeRun $t
}
function Remove-ItemProperty {
    param([string]$LiteralPath, [string]$Name)
    if ($LiteralPath -notlike 'HKCU:*') { throw "unexpected registry delete: $LiteralPath" }
    $t = Read-FakeRun
    $existing = $t.Keys | Where-Object { $_ -ieq $Name } | Select-Object -First 1
    if ($existing) { $t.Remove($existing) }
    Write-FakeRun $t
}
# The real one first asks whether this account has a Run key; a fresh account has none.
function Get-RunValueTable { return Read-FakeRun }
function Set-UserPathEntry { param([string]$Entry, [switch]$Remove) return $false }
function Get-UserStartupFiles {
    if (-not (Test-Path -LiteralPath $script:FakeStartup)) { return @() }
    return @(Get-ChildItem -LiteralPath $script:FakeStartup -File | ForEach-Object { $_.FullName })
}
function Get-SignalRgbServiceInfo {
    if ($env:FAKE_SG_SERVICE -eq '1') { return @{ Name = 'SignalRgb.Service'; StartType = 'Automatic' } }
    return $null
}
function Get-UninstallEntries {
    param([string[]]$Roots, [string]$NameLike)
    if ($env:FAKE_SG_UNINSTALL -eq '1' -and $NameLike -like '*SignalRgb*') {
        return @([pscustomobject]@{ DisplayName = 'SignalRgb'; InstallLocation = 'C:\Fake\SignalRgb' })
    }
    return @()
}
function Test-IsAdmin { return $false }
function Test-OpenRgbLock {
    param([string]$Path)
    return @{ Ok = $false; Message = 'SANDBOX STOP before build'; Url = ''; File = ''; Sha256 = '' }
}
function Read-Host {
    param([string]$Prompt)
    Write-Host "STUB Read-Host: $Prompt"
    return 'N'
}
function Start-Process { throw 'SANDBOX: Start-Process must never be called' }
'@
    $stubs = $stubs.Replace('__RUNFILE__', (Escape-PsSingle $runFile)).Replace('__STARTUP__', (Escape-PsSingle $startup))
    [System.IO.File]::WriteAllText((Join-Path $scripts 'lib.ps1'), ($lib + $stubs))

    foreach ($name in 'setup.ps1', 'setup-user.ps1', 'uninstall-user.ps1', 'uninstall.ps1') {
        $src = Get-Content -LiteralPath (Join-Path $instDir $name) -Raw
        $src = $src.Replace("[Environment]::GetFolderPath('Startup')", "'$(Escape-PsSingle $startup)'")
        [System.IO.File]::WriteAllText((Join-Path $scripts $name), $src)
    }

    return @{
        Root = $root; Scripts = $scripts; Install = $inst; Pd = $pd; Ad = $ad; Lad = $lad
        Startup = $startup; Temp = $tmp; RunFile = $runFile
        AppDataCanvas = (Join-Path $ad 'canvas-rgb')
        LocalCanvas = (Join-Path $lad 'canvas-rgb')
        LocalWebView = (Join-Path $lad 'com.chumby.canvas-rgb')
        RestoreFile = (Join-Path $ad 'canvas-rgb\signalrgb-restore.json')
        BackupDir = (Join-Path $ad 'canvas-rgb\signalrgb-startup-backup')
    }
}

function Invoke-Sandbox($Sb, [string]$Script, [string]$ArgsText, [string]$ExtraEnv = '') {
    $envLines = @(
        ('$env:ProgramData = ''{0}''' -f (Escape-PsSingle $Sb.Pd)),
        ('$env:APPDATA = ''{0}''' -f (Escape-PsSingle $Sb.Ad)),
        ('$env:LOCALAPPDATA = ''{0}''' -f (Escape-PsSingle $Sb.Lad)),
        ('$env:TEMP = ''{0}''' -f (Escape-PsSingle $Sb.Temp)),
        ('$env:FAKE_SG_SERVICE = ''0'''),
        ('$env:FAKE_SG_UNINSTALL = ''0''')
    )
    if ($ExtraEnv) { $envLines += $ExtraEnv }
    $path = Join-Path $Sb.Scripts $Script
    $cmd = ($envLines -join '; ') + ("; & '{0}' {1}; exit `$LASTEXITCODE" -f (Escape-PsSingle $path), $ArgsText)
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = & powershell.exe -NoProfile -Command $cmd 2>&1 | Out-String
    } finally {
        $ErrorActionPreference = $prev
    }
    return @{ Out = $out; Code = $LASTEXITCODE }
}

function Read-FakeRunFile([string]$Path) {
    $obj = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText($Path))
    $h = @{}
    if ($obj) { foreach ($p in $obj.PSObject.Properties) { $h[$p.Name] = [string]$p.Value } }
    return $h
}

function Write-FakeRunFile([string]$Path, [hashtable]$Table) {
    [System.IO.File]::WriteAllText($Path, (ConvertTo-Json -InputObject $Table -Depth 4))
}

function New-LocalCanvasData($Sb) {
    foreach ($sub in 'logs', 'tray', 'diagnostics') {
        New-Item -ItemType Directory -Path (Join-Path $Sb.LocalCanvas $sub) -Force | Out-Null
    }
    [System.IO.File]::WriteAllText((Join-Path $Sb.LocalCanvas 'logs\tray.log'), 'log')
    [System.IO.File]::WriteAllText((Join-Path $Sb.LocalCanvas 'tray\prefs.json'), '{}')
    [System.IO.File]::WriteAllText((Join-Path $Sb.LocalCanvas 'tray\window.json'), '{}')
    [System.IO.File]::WriteAllText((Join-Path $Sb.LocalCanvas 'tray\update.json'), '{}')
    [System.IO.File]::WriteAllText((Join-Path $Sb.LocalCanvas 'tray\onboard-auto-opens'), '2')
    [System.IO.File]::WriteAllText((Join-Path $Sb.LocalCanvas 'diagnostics\diag.zip'), 'zip')
    $wv = Join-Path $Sb.LocalWebView 'EBWebView\Default'
    New-Item -ItemType Directory -Path $wv -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $wv 'Preferences'), '{}')
}

try {
    Test-Case 'A-173: setup.ps1 takes a folder with a trailing backslash and refuses a whole drive' {
        $sb = New-RoundTripSandbox 'a173'
        $r = Invoke-Sandbox $sb 'setup.ps1' ("-InstallDir '{0}\'" -f (Escape-PsSingle $sb.Install))
        Assert-True ($r.Out -match 'SANDBOX STOP before build') "the folder is accepted:`n$($r.Out)"
        Assert-True (-not $r.Out.Contains($sb.Install + '\\')) "no path in the plan has the backslash twice:`n$($r.Out)"
        # Through the .cmd the README names, the closing quote ends up in the folder.
        foreach ($name in 'setup.cmd', 'uninstall.cmd') { Copy-Item -LiteralPath (Join-Path $instDir $name) -Destination $sb.Scripts }
        $typed = Join-Path $sb.Root 'typed.cmd'
        [System.IO.File]::WriteAllText($typed, "@set `"ProgramData=$($sb.Pd)`"`r`n@set `"APPDATA=$($sb.Ad)`"`r`n@set `"LOCALAPPDATA=$($sb.Lad)`"`r`n@call `"$($sb.Scripts)\setup.cmd`" -InstallDir `"$($sb.Install)\`"`r`n@call `"$($sb.Scripts)\setup.cmd`" -InstallDir `"$($sb.Install)\`" -SignalRgb N`r`n")
        $out = & cmd.exe /d /c $typed 2>&1 | Out-String
        Assert-True ($out -match 'SANDBOX STOP before build') "setup.cmd accepts the folder:`n$out"
        Assert-True ($out -match 'has a quote inside') "a switch swallowed by the quote is refused in words:`n$out"
        Assert-True ($out -notmatch 'Illegal characters') "no raw error:`n$out"
        foreach ($root in 'C:\', 'C:\.', 'C:\Windows\..') {
            $r = Invoke-Sandbox $sb 'setup.ps1' "-InstallDir '$root'"
            Assert-True ($r.Out -match 'is a whole drive') "$root is refused:`n$($r.Out)"
            Assert-True ($r.Out -notmatch 'SANDBOX STOP') 'the refusal comes before anything else'
            Assert-True ($r.Code -eq 1) "exit code $($r.Code)"
        }
    }

    # ---- A-172: setup.ps1 only prompts about SignalRGB when it is actually detected
    Test-Case 'A-172: setup.ps1 does not claim SignalRGB is installed or prompt when it is absent' {
        $sb = New-RoundTripSandbox 'a172-absent'
        $r = Invoke-Sandbox $sb 'setup.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-True ($r.Out -match 'SANDBOX STOP before build') "sandbox must stop before build:`n$($r.Out)"
        Assert-True ($r.Out -notmatch 'SignalRGB is installed here') "must not claim SignalRGB is installed:`n$($r.Out)"
        Assert-True ($r.Out -notmatch 'STUB Read-Host') "must not prompt when SignalRGB is absent:`n$($r.Out)"
        Assert-True ($r.Out -match '5\. SignalRGB answer: N') "answer must stay N:`n$($r.Out)"
    }

    Test-Case 'A-172: setup.ps1 still prompts when SignalRGB service is installed' {
        $sb = New-RoundTripSandbox 'a172-service'
        $r = Invoke-Sandbox $sb 'setup.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install)) '$env:FAKE_SG_SERVICE = ''1'''
        Assert-True ($r.Out -match 'SignalRGB is installed here') "must tell user when installed:`n$($r.Out)"
        Assert-True ($r.Out -match 'STUB Read-Host') "must prompt when installed:`n$($r.Out)"
    }

    Test-Case 'A-172: setup.ps1 still prompts when SignalRGB Uninstall entry is present' {
        $sb = New-RoundTripSandbox 'a172-uninstall'
        $r = Invoke-Sandbox $sb 'setup.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install)) '$env:FAKE_SG_UNINSTALL = ''1'''
        Assert-True ($r.Out -match 'SignalRGB is installed here') "must tell user when installed:`n$($r.Out)"
        Assert-True ($r.Out -match 'STUB Read-Host') "must prompt when installed:`n$($r.Out)"
    }

    Test-Case 'A-172: setup.ps1 still prompts when SignalRGB VortxEngine folder is present' {
        $sb = New-RoundTripSandbox 'a172-vortx'
        New-Item -ItemType Directory -Path (Join-Path $sb.Lad 'VortxEngine') -Force | Out-Null
        $r = Invoke-Sandbox $sb 'setup.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-True ($r.Out -match 'SignalRGB is installed here') "must tell user when VortxEngine exists:`n$($r.Out)"
        Assert-True ($r.Out -match 'STUB Read-Host') "must prompt when VortxEngine exists:`n$($r.Out)"
    }

    # ---- A-174: only .lnk startup shortcuts are matched, moved and restored
    Test-Case 'A-174: Find-SignalRgbAutostart matches only .lnk shortcuts, ignoring scripts and urls' {
        $f = Find-SignalRgbAutostart -RunValues @{} -StartupFiles @(
            'C:\S\SignalRgb.lnk',
            'C:\S\SignalRgb Launcher.LNK',
            'C:\S\SignalRgb.cmd',
            'C:\S\SignalRgb.url',
            'C:\S\SignalRgb.bat',
            'C:\S\Other.lnk'
        )
        Assert-Equal @($f.StartupFiles).Count 2 ("expected only .lnk files, got: " + (@($f.StartupFiles) -join ', '))
        Assert-True (@($f.StartupFiles) -contains 'C:\S\SignalRgb.lnk')
        Assert-True (@($f.StartupFiles) -contains 'C:\S\SignalRgb Launcher.LNK')
    }

    Test-Case 'A-174: install leaves SignalRgb.cmd/.url in place, moves SignalRgb.lnk, and uninstall restores everything' {
        $sb = New-RoundTripSandbox 'a174-roundtrip'
        $cmdPath = Join-Path $sb.Startup 'SignalRgb.cmd'
        $urlPath = Join-Path $sb.Startup 'SignalRgb.url'
        $lnkPath = Join-Path $sb.Startup 'SignalRgb.lnk'
        [System.IO.File]::WriteAllText($cmdPath, 'echo signalrgb')
        [System.IO.File]::WriteAllText($urlPath, '[InternetShortcut]')
        [System.IO.File]::WriteAllText($lnkPath, 'shortcut-bytes')

        $r1 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r1.Code 0 $r1.Out
        Assert-True (Test-Path -LiteralPath $cmdPath) 'SignalRgb.cmd must stay in Startup'
        Assert-True (Test-Path -LiteralPath $urlPath) 'SignalRgb.url must stay in Startup'
        foreach ($n in 'SignalRgb.cmd', 'SignalRgb.url') { Assert-True ($r1.Out -match "Startup: left .*\\$([regex]::Escape($n)) in place") "must say it left ${n}:`n$($r1.Out)" }
        Assert-True (-not (Test-Path -LiteralPath $lnkPath)) 'SignalRgb.lnk must be moved aside'

        $r2 = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r2.Code 0 $r2.Out
        Assert-Equal ([System.IO.File]::ReadAllText($cmdPath)) 'echo signalrgb'
        Assert-Equal ([System.IO.File]::ReadAllText($urlPath)) '[InternetShortcut]'
        Assert-Equal ([System.IO.File]::ReadAllText($lnkPath)) 'shortcut-bytes'
        Assert-True (-not (Test-Path -LiteralPath $sb.BackupDir)) 'backup dir cleaned up'
        Assert-True (-not (Test-Path -LiteralPath $sb.RestoreFile)) 'restore record cleaned up'
    }

    Test-Case 'A-174: uninstall over a released-version record containing SignalRgb.cmd refuses cleanly and preserves the file' {
        $sb = New-RoundTripSandbox 'a174-legacy'
        New-Item -ItemType Directory -Path $sb.BackupDir -Force | Out-Null
        $orig = Join-Path $sb.Startup 'SignalRgb.cmd'
        $bak = Join-Path $sb.BackupDir 'SignalRgb.cmd'
        [System.IO.File]::WriteAllText($bak, 'legacy-cmd')
        $rec = [ordered]@{
            version = 1
            runValues = @()
            startupShortcuts = @([pscustomobject]@{ name = 'SignalRgb.cmd'; originalPath = $orig; backupPath = $bak })
        }
        Write-RestoreFile -Path $sb.RestoreFile -Data $rec | Out-Null

        $r = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-True ($r.Code -ne 0) "must refuse non-.lnk entry: $($r.Out)"
        Assert-True ($r.Out -match 'only \.lnk shortcuts are restored') $r.Out
        Assert-Equal ([System.IO.File]::ReadAllText($bak)) 'legacy-cmd' 'backup file must be preserved'
        Assert-True (Test-Path -LiteralPath $sb.RestoreFile) 'restore record must be kept'

        # Asking to delete the data must not delete the only copy of an item that was not put back.
        $r2 = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}' -PurgeConfig" -f (Escape-PsSingle $sb.Install))
        Assert-True ($r2.Code -ne 0) $r2.Out
        Assert-Equal ([System.IO.File]::ReadAllText($bak)) 'legacy-cmd' 'backup file must survive -PurgeConfig'
        Assert-True $r2.Out.Contains($sb.BackupDir) "must say where the item is:`n$($r2.Out)"
    }

    # ---- A-175: install, install again with new entries, uninstall -> nothing lost
    Test-Case 'A-175: re-running install adds new entries to the record, turns them off, and uninstall puts all of them back' {
        $sb = New-RoundTripSandbox 'a175-rerun'
        $oldCmd = '"C:\Old\SignalRgbLauncher.exe" --silent'
        $newCmd = '"C:\New\SignalRgbLauncher.exe" --tray'
        Write-FakeRunFile $sb.RunFile @{ 'SignalRgb' = $oldCmd }
        $lnk1 = Join-Path $sb.Startup 'SignalRgb.lnk'
        $script1 = Join-Path $sb.Startup 'SignalRgb.cmd'
        [System.IO.File]::WriteAllText($lnk1, 'lnk1')
        [System.IO.File]::WriteAllText($script1, 'cmd1')

        # First install: records and disables Run value SignalRgb and Startup SignalRgb.lnk; leaves SignalRgb.cmd.
        $r1 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r1.Code 0 $r1.Out

        # User reinstalls SignalRGB: its recorded Run value and shortcut are back, and a new shortcut and a
        # new Run value appear.
        [System.IO.File]::WriteAllText($lnk1, 'lnk1 again')
        $lnk2 = Join-Path $sb.Startup 'SignalRgb2.lnk'
        [System.IO.File]::WriteAllText($lnk2, 'lnk2')
        $runMid = Read-FakeRunFile $sb.RunFile
        $runMid['SignalRgb'] = $oldCmd
        $runMid['SignalRgbLauncher'] = $newCmd
        Write-FakeRunFile $sb.RunFile $runMid

        # Second install: the person said yes again, so everything is off, and the record holds all of it.
        $r2 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r2.Code 0 $r2.Out
        foreach ($p in $lnk1, $lnk2) { Assert-True (-not (Test-Path -LiteralPath $p)) "still starts with Windows: $p`n$($r2.Out)" }
        $runAfter2 = Read-FakeRunFile $sb.RunFile
        foreach ($n in 'SignalRgb', 'SignalRgbLauncher') { Assert-True (-not $runAfter2.ContainsKey($n)) "Run value $n must be off:`n$($r2.Out)" }
        $rec2 = Read-RestoreFile -Path $sb.RestoreFile
        Assert-Equal (@($rec2.runValues | ForEach-Object { $_.name } | Sort-Object) -join ',') 'SignalRgb,SignalRgbLauncher'
        Assert-Equal (@($rec2.startupShortcuts | ForEach-Object { $_.name } | Sort-Object) -join ',') 'SignalRgb.lnk,SignalRgb2.lnk'
        Assert-True (-not (Test-Path -LiteralPath "$($sb.RestoreFile).new")) 'no half-written record left'

        # Uninstall: puts every entry back and leaves the script alone.
        $r3 = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r3.Code 0 $r3.Out
        Assert-Equal ([System.IO.File]::ReadAllText($lnk1)) 'lnk1 again'
        Assert-Equal ([System.IO.File]::ReadAllText($lnk2)) 'lnk2'
        Assert-Equal ([System.IO.File]::ReadAllText($script1)) 'cmd1'
        $runFinal = Read-FakeRunFile $sb.RunFile
        Assert-Equal $runFinal['SignalRgb'] $oldCmd
        Assert-Equal $runFinal['SignalRgbLauncher'] $newCmd
        Assert-True (-not (Test-Path -LiteralPath $sb.BackupDir)) 'backup dir cleaned up'
        Assert-True (-not (Test-Path -LiteralPath $sb.RestoreFile)) 'restore record cleaned up'
    }

    Test-Case 'A-175: re-running install when the restore record is corrupt leaves all startup entries alone' {
        $sb = New-RoundTripSandbox 'a175-corrupt'
        New-Item -ItemType Directory -Path $sb.AppDataCanvas -Force | Out-Null
        [System.IO.File]::WriteAllText($sb.RestoreFile, '{not json')
        $lnk = Join-Path $sb.Startup 'SignalRgb.lnk'
        [System.IO.File]::WriteAllText($lnk, 'lnk')
        Write-FakeRunFile $sb.RunFile @{ 'SignalRgb' = '"C:\x\SignalRgb.exe"' }

        $r = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        # 3 tells the wizard to say that SignalRGB still starts with Windows.
        Assert-Equal $r.Code 3 $r.Out
        Assert-Equal ([System.IO.File]::ReadAllText($sb.RestoreFile)) '{not json'
        Assert-True (Test-Path -LiteralPath $lnk) 'shortcut must stay in place when record is kept'
        Assert-Equal (Read-FakeRunFile $sb.RunFile)['SignalRgb'] '"C:\x\SignalRgb.exe"' 'Run value must stay in place'
    }

    Test-Case 'A-175: a first install that found nothing does not stop a later one from turning SignalRGB off' {
        $sb = New-RoundTripSandbox 'a175-empty'
        Write-FakeRunFile $sb.RunFile @{}
        $r1 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r1.Code 0 $r1.Out
        $cmd = '"C:\x\SignalRgb.exe"'
        $run = Read-FakeRunFile $sb.RunFile; $run['SignalRgb'] = $cmd; Write-FakeRunFile $sb.RunFile $run
        $r2 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r2.Code 0 $r2.Out
        Assert-True (-not (Read-FakeRunFile $sb.RunFile).ContainsKey('SignalRgb')) $r2.Out
        $r3 = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r3.Code 0 $r3.Out
        Assert-Equal (Read-FakeRunFile $sb.RunFile)['SignalRgb'] $cmd
    }

    Test-Case 'A-175: uninstall never deletes a shortcut that an earlier version set aside without recording it' {
        foreach ($purge in '', ' -PurgeConfig') {
            $sb = New-RoundTripSandbox ('a175-unrecorded' + $purge.Trim())
            Write-FakeRunFile $sb.RunFile @{ 'SignalRgb' = '"C:\x\SignalRgb.exe"' }
            $r1 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
            Assert-Equal $r1.Code 0 $r1.Out
            New-Item -ItemType Directory -Path $sb.BackupDir -Force | Out-Null
            $only = Join-Path $sb.BackupDir 'SignalRgb.lnk'
            [System.IO.File]::WriteAllText($only, 'only copy')
            $r2 = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'$purge" -f (Escape-PsSingle $sb.Install))
            Assert-Equal $r2.Code 0 $r2.Out
            Assert-True (Test-Path -LiteralPath $only) "the only copy was deleted:`n$($r2.Out)"
            Assert-Equal (Read-FakeRunFile $sb.RunFile)['SignalRgb'] '"C:\x\SignalRgb.exe"'
        }
    }

    Test-Case 'A-175: partial failure while moving startup shortcuts allows clean uninstall of the rest' {
        $sb = New-RoundTripSandbox 'a175-partial'
        $lnkA = Join-Path $sb.Startup 'SignalRgbA.lnk'
        $lnkB = Join-Path $sb.Startup 'SignalRgbB.lnk'
        [System.IO.File]::WriteAllText($lnkA, 'A')
        [System.IO.File]::WriteAllText($lnkB, 'B')
        # Hold the second shortcut open with no sharing so Move-Item fails after moving the first.
        $held = [System.IO.File]::Open($lnkB, 'Open', 'ReadWrite', 'None')
        try {
            $r1 = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
            Assert-True ($r1.Code -ne 0) "setup-user.ps1 must fail when Move-Item fails: $($r1.Out)"
        } finally { $held.Dispose() }

        Assert-True (Test-Path -LiteralPath $lnkB) 'failed shortcut stayed at original path'
        Assert-True (Test-Path -LiteralPath $sb.RestoreFile) 'restore record was written before any move'

        $r2 = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r2.Code 0 $r2.Out
        Assert-Equal ([System.IO.File]::ReadAllText($lnkA)) 'A'
        Assert-Equal ([System.IO.File]::ReadAllText($lnkB)) 'B'
        Assert-True (-not (Test-Path -LiteralPath $sb.BackupDir)) 'backup dir cleaned up'
        Assert-True (-not (Test-Path -LiteralPath $sb.RestoreFile)) 'restore record cleaned up'
    }

    Test-Case 'A-175: when a backup file with the same name already exists, install leaves the shortcut and backup untouched' {
        $sb = New-RoundTripSandbox 'a175-existing-backup'
        New-Item -ItemType Directory -Path $sb.BackupDir -Force | Out-Null
        $bak = Join-Path $sb.BackupDir 'SignalRgb.lnk'
        $lnk = Join-Path $sb.Startup 'SignalRgb.lnk'
        [System.IO.File]::WriteAllText($bak, 'existing-backup')
        [System.IO.File]::WriteAllText($lnk, 'current-shortcut')

        $r = Invoke-Sandbox $sb 'setup-user.ps1' ("-InstallDir '{0}' -SignalRgb Y" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r.Code 0 $r.Out
        Assert-Equal ([System.IO.File]::ReadAllText($bak)) 'existing-backup' 'pre-existing backup must not be overwritten'
        Assert-Equal ([System.IO.File]::ReadAllText($lnk)) 'current-shortcut' 'shortcut must stay in place'
    }

    # ---- A-180: -PurgeConfig deletes both exact LOCALAPPDATA folders safely and explains what goes
    Test-Case 'A-180: uninstall-user.ps1 without -PurgeConfig keeps APPDATA and both LOCALAPPDATA folders' {
        $sb = New-RoundTripSandbox 'a180-keep'
        New-Item -ItemType Directory -Path $sb.AppDataCanvas -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $sb.AppDataCanvas 'config.toml'), 'cfg')
        New-LocalCanvasData $sb

        $r = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}'" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r.Code 0 $r.Out
        Assert-True (Test-Path -LiteralPath (Join-Path $sb.AppDataCanvas 'config.toml')) 'APPDATA kept'
        Assert-True (Test-Path -LiteralPath (Join-Path $sb.LocalCanvas 'logs\tray.log')) 'LOCALAPPDATA canvas-rgb kept'
        Assert-True (Test-Path -LiteralPath (Join-Path $sb.LocalWebView 'EBWebView\Default\Preferences')) 'LOCALAPPDATA webview kept'
    }

    Test-Case 'A-180: uninstall-user.ps1 -PurgeConfig deletes APPDATA and both LOCALAPPDATA folders and nothing else' {
        $sb = New-RoundTripSandbox 'a180-purge'
        New-Item -ItemType Directory -Path $sb.AppDataCanvas -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $sb.AppDataCanvas 'config.toml'), 'cfg')
        New-LocalCanvasData $sb
        $otherAd = Join-Path $sb.Ad 'other-app'; New-Item -ItemType Directory -Path $otherAd -Force | Out-Null
        $otherLad = Join-Path $sb.Lad 'other-app'; New-Item -ItemType Directory -Path $otherLad -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $otherAd 'keep.txt'), 'keep1')
        [System.IO.File]::WriteAllText((Join-Path $otherLad 'keep.txt'), 'keep2')

        $r = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}' -PurgeConfig" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r.Code 0 $r.Out
        Assert-True (-not (Test-Path -LiteralPath $sb.AppDataCanvas)) "APPDATA\canvas-rgb must be gone:`n$($r.Out)"
        Assert-True (-not (Test-Path -LiteralPath $sb.LocalCanvas)) "LOCALAPPDATA\canvas-rgb must be gone:`n$($r.Out)"
        Assert-True (-not (Test-Path -LiteralPath $sb.LocalWebView)) "LOCALAPPDATA\com.chumby.canvas-rgb must be gone:`n$($r.Out)"
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $otherAd 'keep.txt'))) 'keep1'
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $otherLad 'keep.txt'))) 'keep2'
    }

    Test-Case 'A-180: uninstall-user.ps1 -PurgeConfig refuses a junction at LOCALAPPDATA\canvas-rgb' {
        $sb = New-RoundTripSandbox 'a180-junction-root'
        $victim = Join-Path $sb.Root 'victim'; New-Item -ItemType Directory -Path $victim -Force | Out-Null
        $canary = Join-Path $victim 'canary.txt'; [System.IO.File]::WriteAllText($canary, 'precious')
        New-Junction $sb.LocalCanvas $victim
        try {
            $r = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}' -PurgeConfig" -f (Escape-PsSingle $sb.Install))
            Assert-True ($r.Code -ne 0) "must fail on junction:`n$($r.Out)"
            Assert-True ($r.Out -match 'STOP:.*junction or symbolic link') $r.Out
            Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
        } finally { & cmd.exe /c rmdir "$($sb.LocalCanvas)" | Out-Null }
    }

    Test-Case 'A-180: uninstall-user.ps1 -PurgeConfig refuses a junction inside LOCALAPPDATA\com.chumby.canvas-rgb' {
        $sb = New-RoundTripSandbox 'a180-junction-inside'
        New-LocalCanvasData $sb
        $victim = Join-Path $sb.Root 'victim2'; New-Item -ItemType Directory -Path $victim -Force | Out-Null
        $canary = Join-Path $victim 'canary.txt'; [System.IO.File]::WriteAllText($canary, 'precious')
        $link = Join-Path $sb.LocalWebView 'link-out'
        New-Junction $link $victim
        try {
            $r = Invoke-Sandbox $sb 'uninstall-user.ps1' ("-InstallDir '{0}' -PurgeConfig" -f (Escape-PsSingle $sb.Install))
            Assert-True ($r.Code -ne 0) "must fail on inner junction:`n$($r.Out)"
            Assert-True ($r.Out -match 'STOP:.*junction or symbolic link') $r.Out
            Assert-True (Test-Path -LiteralPath (Join-Path $sb.LocalWebView 'EBWebView\Default\Preferences')) 'nothing deleted before refusal'
            Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
        } finally { & cmd.exe /c rmdir "$link" | Out-Null }
    }

    Test-Case 'A-180: uninstall.ps1 -WhatIf -PurgeConfig lists both LOCALAPPDATA folders in the plan' {
        $sb = New-RoundTripSandbox 'a180-plan'
        $r = Invoke-Sandbox $sb 'uninstall.ps1' ("-InstallDir '{0}' -PurgeConfig -WhatIf" -f (Escape-PsSingle $sb.Install))
        Assert-Equal $r.Code 0 $r.Out
        Assert-True $r.Out.Contains($sb.LocalCanvas) "plan must name $($sb.LocalCanvas):`n$($r.Out)"
        Assert-True $r.Out.Contains($sb.LocalWebView) "plan must name $($sb.LocalWebView):`n$($r.Out)"
    }

    Test-Case 'A-180: uninstall.ps1 -PurgeConfig refuses a junction at LOCALAPPDATA\canvas-rgb before any prompt' {
        $sb = New-RoundTripSandbox 'a180-driver-junction'
        $victim = Join-Path $sb.Root 'victim3'; New-Item -ItemType Directory -Path $victim -Force | Out-Null
        $canary = Join-Path $victim 'canary.txt'; [System.IO.File]::WriteAllText($canary, 'precious')
        New-Junction $sb.LocalCanvas $victim
        try {
            $r = Invoke-Sandbox $sb 'uninstall.ps1' ("-InstallDir '{0}' -PurgeConfig" -f (Escape-PsSingle $sb.Install))
            Assert-True ($r.Code -ne 0) "must fail on junction:`n$($r.Out)"
            Assert-True ($r.Out -match 'STOP:.*junction or symbolic link') $r.Out
            Assert-True (-not ($r.Out -match 'Requesting elevation')) 'must refuse before UAC prompt'
            Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
        } finally { & cmd.exe /c rmdir "$($sb.LocalCanvas)" | Out-Null }
    }

    Test-Case 'A-180: lib.ps1 AppIdentifier matches app/src-tauri/tauri.conf.json identifier' {
        $conf = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText((Join-Path $instDir '..\app\src-tauri\tauri.conf.json')))
        $c = Get-CanvasConst
        Assert-Equal $c.AppIdentifier $conf.identifier 'AppIdentifier must match tauri.conf.json'
    }

    Test-Case 'A-180: Inno purge question names settings, logs, diagnostics, tray preferences, window position and editor data' {
        $un = Get-IssFunction 'function InitializeUninstall'
        foreach ($word in 'settings', 'fan', 'logs', 'diagnostics', 'tray preferences', 'window position', 'editor') {
            Assert-True ($un -match [regex]::Escape($word)) "purge prompt must mention '$word'"
        }
    }
} finally {
    foreach ($d in Get-ChildItem -LiteralPath $dir -Recurse -Force -Directory -ErrorAction SilentlyContinue) {
        if ($d.Attributes -band [System.IO.FileAttributes]::ReparsePoint) { & cmd.exe /c "rmdir `"$($d.FullName)`"" | Out-Null }
    }
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
}

Complete-Tests 'InstallRoundTrip'
