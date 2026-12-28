$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# Payload mode, Inno-mode entry decisions and the shape of the Inno script. Temp folders, strings and
# source reads only: no HKLM, no Program Files, no service, no elevation.
$instDir = Join-Path $PSScriptRoot '..'
$iss = Get-Content -LiteralPath (Join-Path $instDir 'inno\canvas-rgb.iss') -Raw
$dir = Join-Path ([System.IO.Path]::GetTempPath()) ("canvas-rgb-payload-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
try {
    Test-Case 'payload: -PayloadDir wins over -RepoRoot' {
        Assert-Equal (Resolve-PayloadSource -PayloadDir 'C:\p' -RepoRoot 'C:\r') 'C:\p'
    }
    Test-Case 'payload: repo mode uses target\release' {
        Assert-Equal (Resolve-PayloadSource -RepoRoot 'C:\r') 'C:\r\target\release'
    }
    Test-Case 'payload: neither given is an error' {
        Assert-Throws { Resolve-PayloadSource } 'PayloadDir'
    }
    Test-Case 'payload: copy plan lists the four exes and copies from a separate folder' {
        $plan = @(Get-PayloadCopyPlan -SourceDir 'C:\payload' -InstallDir 'C:\Program Files\canvas-rgb')
        Assert-Equal $plan.Count 4
        Assert-Equal (($plan | ForEach-Object { $_.Exe }) -join ',') 'canvas-rgbd.exe,canvas-rgb.exe,canvas-rgb-svc.exe,canvas-rgb-cli.exe'
        Assert-True (@($plan | Where-Object { -not $_.Copy }).Count -eq 0) 'every row should copy'
        Assert-Equal $plan[0].To 'C:\Program Files\canvas-rgb\canvas-rgbd.exe'
    }
    Test-Case 'payload: source equal to the install dir is not copied (Inno already put the files there)' {
        foreach ($src in 'C:\Program Files\canvas-rgb', 'c:\program files\CANVAS-RGB\', 'C:\Program Files\canvas-rgb\.') {
            $plan = @(Get-PayloadCopyPlan -SourceDir $src -InstallDir 'C:\Program Files\canvas-rgb')
            Assert-True (@($plan | Where-Object { $_.Copy }).Count -eq 0) "should not copy for [$src]"
        }
    }
    Test-Case 'payload: a copy plan applied to temp folders moves the files; same folder leaves them alone' {
        $src = Join-Path $dir 'src'; $dst = Join-Path $dir 'dst'
        New-Item -ItemType Directory -Path $src, $dst | Out-Null
        foreach ($e in 'canvas-rgbd.exe', 'canvas-rgb.exe', 'canvas-rgb-svc.exe', 'canvas-rgb-cli.exe') { [System.IO.File]::WriteAllText((Join-Path $src $e), $e) }
        foreach ($row in (Get-PayloadCopyPlan -SourceDir $src -InstallDir $dst)) { if ($row.Copy) { Copy-Item -LiteralPath $row.From -Destination $row.To -Force } }
        Assert-Equal ([System.IO.File]::ReadAllText((Join-Path $dst 'canvas-rgb-svc.exe'))) 'canvas-rgb-svc.exe'
        foreach ($row in (Get-PayloadCopyPlan -SourceDir $dst -InstallDir $dst)) { Assert-True (-not $row.Copy) 'same folder must not copy' }
    }

    Test-Case 'install entries: script mode writes its own entry, shortcut and uninstaller copy' {
        $d = Get-InstallEntryDecision -InnoMode $false
        Assert-True ($d.WriteUninstallEntry -and $d.WriteStartMenu -and $d.CopyUninstaller -and -not $d.RemoveLegacyEntry)
    }
    Test-Case 'install entries: Inno mode writes none and removes the older script entry (ONE Installed apps entry)' {
        $d = Get-InstallEntryDecision -InnoMode $true
        Assert-True (-not $d.WriteUninstallEntry -and -not $d.WriteStartMenu -and -not $d.CopyUninstaller -and $d.RemoveLegacyEntry)
    }
    Test-Case 'keys: the script key and the Inno key differ, and the Inno key is canvas-rgb_is1' {
        $c = Get-CanvasConst
        Assert-True ($c.UninstallKey -ne $c.InnoUninstallKey)
        Assert-True ($c.InnoUninstallKey -like '*\Uninstall\canvas-rgb_is1')
    }
    Test-Case 'uninstall: script mode removes the install dir, both entries and the shortcut' {
        $d = Get-UninstallRemovalDecision -InnoMode $false
        Assert-True ($d.RemoveInstallDir -and $d.RemoveScriptEntry -and $d.RemoveInnoEntry -and $d.RemoveShortcut)
    }
    Test-Case 'uninstall: Inno mode leaves the install dir, entries and shortcut to Inno' {
        $d = Get-UninstallRemovalDecision -InnoMode $true
        Assert-True (-not ($d.RemoveInstallDir -or $d.RemoveScriptEntry -or $d.RemoveInnoEntry -or $d.RemoveShortcut))
    }

    Test-Case 'setup-elevated.ps1: takes -PayloadDir and -InnoMode, RepoRoot is optional' {
        $cmd = Get-Command (Join-Path $instDir 'setup-elevated.ps1')
        Assert-True ($cmd.Parameters.ContainsKey('PayloadDir')) 'PayloadDir'
        Assert-True ($cmd.Parameters.ContainsKey('InnoMode')) 'InnoMode'
        $mandatory = $cmd.Parameters['RepoRoot'].Attributes | Where-Object { $_ -is [System.Management.Automation.ParameterAttribute] } | ForEach-Object { $_.Mandatory }
        Assert-True (-not ($mandatory -contains $true)) 'RepoRoot must not be mandatory'
    }
    Test-Case 'setup-elevated.ps1 in payload mode refuses to run unelevated, before it touches anything' {
        if (Test-IsAdmin) { return }   # never run the real thing elevated from a test
        $log = Join-Path $dir 'elevated.log'
        $pd = Join-Path $dir 'never-created'
        $out = & powershell.exe -NoProfile -File (Join-Path $instDir 'setup-elevated.ps1') -PayloadDir $dir -InstallDir $pd -OpenRgbZip 'x.zip' -InnoMode -LogFile $log 2>&1
        Assert-True ($LASTEXITCODE -ne 0) 'should exit non-zero'
        Assert-True (($out -join "`n") -match 'must run elevated') 'should say it must run elevated'
        Assert-True (-not (Test-Path -LiteralPath $pd)) 'install dir must not be created'
    }
    Test-Case 'uninstall-elevated.ps1 takes -InnoMode and removes the install dir only through the decision' {
        $cmd = Get-Command (Join-Path $instDir 'uninstall-elevated.ps1')
        Assert-True ($cmd.Parameters.ContainsKey('InnoMode')) 'InnoMode'
        $src = Get-Content -LiteralPath (Join-Path $instDir 'uninstall-elevated.ps1') -Raw
        Assert-True ($src -match 'Get-UninstallRemovalDecision') 'uses the decision'
        Assert-True ($src -match 'if \(\$rm\.RemoveInstallDir\)') 'the install dir removal is gated'
        # Stop and restore-bios still precede any removal in Inno mode too.
        Assert-True ($src.IndexOf('Stop-Service -Name') -lt $src.IndexOf('Invoke-RestoreBios -Exe $svcExe')) 'service stops before --restore-bios'
        Assert-True ($src.IndexOf('Invoke-RestoreBios -Exe $svcExe') -lt $src.IndexOf('Get-UninstallRemovalDecision')) '--restore-bios before any removal'
    }
    Test-Case 'setup.ps1 (repo path) still passes -RepoRoot and never -PayloadDir or -InnoMode' {
        $src = Get-Content -LiteralPath (Join-Path $instDir 'setup.ps1') -Raw
        Assert-True ($src -match '-RepoRoot "\{1\}"') 'RepoRoot kept'
        Assert-True ($src -notmatch 'PayloadDir|InnoMode') 'script path is unchanged'
    }
    Test-Case 'every installer script parses' {
        foreach ($f in Get-ChildItem -LiteralPath $instDir -Filter '*.ps1') {
            $errs = $null
            [void][System.Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$null, [ref]$errs)
            Assert-True (@($errs).Count -eq 0) "$($f.Name): $(@($errs)[0])"
        }
    }

    # The .iss: what the compiled installer is allowed to do.
    Test-Case 'iss: admin install, AppId canvas-rgb, publisher, icon, licence' {
        foreach ($needle in 'AppId=canvas-rgb', 'PrivilegesRequired=admin', 'AppPublisher=Luke Edwards', 'icon.ico', 'LicenseFile=..\..\LICENSE', 'UsePreviousAppDir=yes') {
            Assert-True ($iss.Contains($needle)) "missing $needle"
        }
    }
    Test-Case 'setup-user.ps1: no daemon Run key is written, a stale one is deleted (#6)' {
        $su = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-user.ps1'))
        Assert-True ($su -notmatch 'Set-ItemProperty[^\r\n]*RunKeyDaemon') 'setup-user.ps1 must not write the daemon Run value'
        Assert-True ($su -match 'Remove-ItemProperty[^\r\n]*RunKeyDaemon') 'setup-user.ps1 must delete a stale daemon Run value'
        Assert-True ($su -match 'Set-ItemProperty[^\r\n]*RunKeyTray') 'the tray Run value is still written'
    }
    Test-Case 'iss: the per-user step runs as the original user, the machine step does not' {
        Assert-True ($iss -match "setup-user\.ps1'\), Args, True") 'setup-user.ps1 must run with AsOriginalUser=True'
        Assert-True ($iss -match "setup-elevated\.ps1'\), Args, False") 'setup-elevated.ps1 must run elevated'
    }
    Test-Case 'iss: install order is fetch OpenRGB, stop service, copy files, machine script, user script' {
        $a = $iss.IndexOf('fetch-openrgb.ps1''), ''-OutDir'); $b = $iss.IndexOf('stop-canvas.ps1''), ''-LogFile')
        $c2 = $iss.IndexOf('setup-elevated.ps1''), Args'); $d = $iss.IndexOf('setup-user.ps1''), Args')
        Assert-True (($a -gt 0) -and ($a -lt $b) -and ($b -lt $c2) -and ($c2 -lt $d)) "order $a $b $c2 $d"
        Assert-True ($iss.IndexOf('function PrepareToInstall') -lt $iss.IndexOf('procedure CurStepChanged')) 'prepare precedes post-install'
    }
    Test-Case 'iss: the fans-to-BIOS step runs in InitializeUninstall and a failure returns False (nothing removed)' {
        $a = $iss.IndexOf('function InitializeUninstall: Boolean;')
        $b = $iss.IndexOf('procedure CurUninstallStepChanged')
        Assert-True (($a -gt 0) -and ($a -lt $b)) 'InitializeUninstall comes first'
        $body = $iss.Substring($a, $b - $a)
        Assert-True ($body -match 'uninstall-elevated\.ps1''\), Args, False, Code\)') 'elevated uninstall runs there'
        Assert-True ($body -match 'Result := False;\s+end;\s+end;') 'a failed elevated step ends with Result := False'
        Assert-True ($body -notmatch 'RaiseException') 'no reliance on exception behaviour'
        $c1 = $iss.Substring($b)
        Assert-True ($c1 -notmatch 'uninstall-elevated') 'the user step does not run the machine script'
        Assert-True ($c1 -match "uninstall-user\.ps1") 'the per-user cleanup follows at usUninstall'
    }
    Test-Case 'iss: Inno confirmation text says the service is already stopped' {
        Assert-True ($iss -match 'ConfirmUninstall=.*stopped running') 'honest confirm text'
    }
    Test-Case 'iss: the program folder goes with an uninstall when it is empty, also when the folder check made it (#1142)' {
        $dirs = [regex]::Match($iss, '(?s)\r?\n\[Dirs\]\r?\n.*?(?=\r?\n\[)')
        Assert-True $dirs.Success 'the [Dirs] section is found'
        Assert-True ($dirs.Value -match '(?m)^Name: "\{app\}"; Flags: uninsalwaysuninstall\r?$') 'the uninstaller always tries {app}'
    }
    Test-Case 'iss: early failures stop Setup before any copy; late failures give a non-zero exit code' {
        $p = $iss.IndexOf('function PrepareToInstall'); $q = $iss.IndexOf('procedure CurStepChanged')
        $prep = $iss.Substring($p, $q - $p)
        foreach ($n in 'preflight.ps1', 'fetch-openrgb.ps1', 'stop-canvas.ps1') { Assert-True ($prep.Contains($n)) "$n runs in PrepareToInstall" }
        Assert-True ($prep.IndexOf('preflight.ps1') -lt $prep.IndexOf('fetch-openrgb.ps1')) 'preflight first'
        Assert-True ($iss -match 'function GetCustomSetupExitCode: Integer') 'custom exit code'
        Assert-True ($iss -match 'FFailCode := 10') 'machine step failure sets a code'
        Assert-True ($iss -match 'FFailCode := 11') 'user step failure sets a code'
        Assert-True ($iss -match 'wpFinished') 'failure page text'
    }
    Test-Case 'iss: SignalRGB defaults to N and PawnIO is never bundled' {
        Assert-True ($iss -match "GetParam\('SIGNALRGB', 'N'\)") 'default N'
        Assert-True ($iss -match 'False, False\);') 'checkbox page, nothing ticked'
        Assert-True ($iss -notmatch '(?i)Source:.*pawn') 'PawnIO must not be a [Files] source'
    }
    Test-Case 'iss: /UPDATE relaunches the tray with --after-update, a plain /SILENT with --onboard' {
        Assert-True ($iss -match "(?s)function IsUpdateRun: Boolean;.*?Uppercase\(ParamStr\(I\)\) = '/UPDATE'") 'IsUpdateRun reads /UPDATE'
        $body = Get-IssFunction 'procedure CurStepChanged(' $iss
        Assert-True ($body -match 'if ShouldLaunchTrayOnFinish\(WizardSilent, IsVerySilent, IsUpdateRun, IsServiceUpdateRun\) then') 'the relaunch is gated by the decision function'
        # The guarded statement, with its strings blanked, holds both launches and nothing else.
        $guard = Get-GuardedStatement $body 'if ShouldLaunchTrayOnFinish(WizardSilent, IsVerySilent, IsUpdateRun, IsServiceUpdateRun)'
        Assert-Equal ([regex]::Matches($guard, 'ExecAsOriginalUser').Count) 2 'the guard starts the tray once, with one of the two arguments'
        # The arguments themselves, read from the text with its strings intact.
        Assert-True ($body -match "(?s)if IsUpdateRun then\s+ExecAsOriginalUser\(ExpandConstant\('\{app\}\\canvas-rgb\.exe'\), '--after-update'") '/UPDATE starts --after-update'
        Assert-True ($body -match "(?s)else\s+ExecAsOriginalUser\(ExpandConstant\('\{app\}\\canvas-rgb\.exe'\), '--onboard'") 'a plain silent run keeps --onboard'
        $a = $body.IndexOf('if ShouldLaunchTrayOnFinish('); $b = $body.IndexOf("'--after-update'"); $c = $body.IndexOf("'--onboard'")
        Assert-True (($a -ge 0) -and ($a -lt $b) -and ($b -lt $c)) "both launches follow the guard, --after-update first ($a $b $c)"
        Assert-True ($iss -match 'Parameters: "--onboard"[^\r\n]*skipifsilent') 'the wizard launch is unchanged'
    }
    Test-Case 'iss: Setup started as administrator by a person ends before anything, every token kind (#1166)' {
        $fn = Get-IssFunction 'function RefuseRaisedStart(' $iss
        $m = [regex]::Match($fn, '(?s)Result\s*:=\s*([^;]+);')
        Assert-True $m.Success 'RefuseRaisedStart must set Result'
        $names = 'SilentRun', 'UpdateRun', 'ServiceUpdateRun', 'RaisedBySetup', 'Kind', 'Elevated', 'UacOn', 'BuiltInAdmin', 'IsSystem'
        $ps = [regex]::Replace($m.Groups[1].Value, '\b(and|or|not)\b', { param($x) '-' + $x.Groups[1].Value }, 'IgnoreCase')
        $ps = [regex]::Replace($ps, '\b(' + ($names -join '|') + ')\b', { param($x) '$' + $x.Groups[1].Value }) -replace '\$Kind = (\d)', '$$Kind -eq $1'
        $ps = $ps -replace '\s+', ' '  # PowerShell ends a statement at a line break that Pascal does not
        $decide = [scriptblock]::Create("param(`$" + ($names -join ', $') + ") $ps")
        # Kind, Elevated, UacOn, BuiltInAdmin, IsSystem, refused: the table of canvas_proto::elevation::must_refuse.
        $tokens = @(
            @(3, $false, $true,  $false, $false, $false), # administrator, normal start
            @(2, $true,  $true,  $false, $false, $true),  # administrator, Run as administrator
            @(1, $false, $true,  $false, $false, $false), # standard user, normal start
            @(1, $true,  $false, $false, $false, $false), # UAC off, administrator
            @(1, $false, $false, $false, $false, $false), # UAC off, standard user
            @(1, $true,  $true,  $true,  $false, $false), # built-in Administrator
            @(1, $true,  $false, $true,  $false, $false), # built-in Administrator, UAC off
            @(2, $true,  $true,  $true,  $false, $true),  # built-in Administrator with UAC on for it, raised
            @(1, $true,  $true,  $false, $true,  $true),  # SYSTEM
            @(1, $true,  $true,  $false, $false, $true)   # an unsplit administrator token with UAC on
        )
        foreach ($r in $tokens) {
            Assert-Equal (& $decide $false $false $false $false $r[0] $r[1] $r[2] $r[3] $r[4]) $r[5] "by hand: $($r -join ', ')"
            foreach ($skip in 0..3) { # a silent run, an update, a service update and Inno's own raised copy never refuse
                $flags = @($false, $false, $false, $false); $flags[$skip] = $true
                Assert-Equal (& $decide $flags[0] $flags[1] $flags[2] $flags[3] $r[0] $r[1] $r[2] $r[3] $r[4]) $false "skip $skip`: $($r -join ', ')"
            }
        }
        $raised = Get-IssFunction 'function IsRaisedBySetup:' $iss
        Assert-True ($raised -match 'GetCmdTail' -and $raised -notmatch 'ParamStr\(') 'Inno hides /SPAWNWND= from ParamStr, so the command line is read'
        $init = Get-IssFunction 'function InitializeSetup:' $iss
        Assert-True ($init -match '(?s)else if StartedAsAdministrator then\s+begin\s+SuppressibleMsgBox\(.*?Nothing was installed or changed\..*?Result := False;') 'InitializeSetup ends the run'
    }
    Test-Case 'iss: the tray relaunch decision, every input combination (#552)' {
        # Inno's Pascal cannot be run here without ISCC, so the decision is taken from the script's own
        # function and evaluated for every combination of its four inputs. A change to the expression
        # alone cannot pass: each row below is the rule, written out.
        $fn = Get-IssFunction 'function ShouldLaunchTrayOnFinish(' $iss
        $m = [regex]::Match($fn, '(?s)Result\s*:=\s*([^;]+);')
        Assert-True $m.Success 'ShouldLaunchTrayOnFinish must set Result'
        $expr = $m.Groups[1].Value.Trim()
        foreach ($id in ([regex]::Matches($expr, '[A-Za-z_][A-Za-z0-9_]*') | ForEach-Object { $_.Value })) {
            Assert-True (@('SilentRun', 'VerySilent', 'UpdateRun', 'ServiceUpdateRun', 'and', 'or', 'not') -contains $id) "the decision may use only its four inputs and and/or/not, not [$id]"
        }
        # Pascal's and/or/not map to PowerShell's -and/-or/-not, but Pascal's 'and' binds tighter than 'or'
        # while PowerShell gives -and and -or equal precedence: keep the .iss expression fully parenthesized.
        $ps = [regex]::Replace($expr, '\b(and|or|not)\b', { param($x) '-' + $x.Groups[1].Value }, 'IgnoreCase')
        $ps = [regex]::Replace($ps, '\b(SilentRun|VerySilent|UpdateRun|ServiceUpdateRun)\b', { param($x) '$' + $x.Groups[1].Value })
        $decide = [scriptblock]::Create("param(`$SilentRun, `$VerySilent, `$UpdateRun, `$ServiceUpdateRun) $ps")
        # Rows: SilentRun, VerySilent, UpdateRun, ServiceUpdateRun, expected.
        $rows = @(
            @($true,  $false, $false, $false, $true),  # /SILENT: --onboard
            @($true,  $true,  $false, $false, $false), # plain /VERYSILENT: nothing
            @($true,  $false, $true,  $false, $true),  # /SILENT /UPDATE: --after-update
            @($true,  $true,  $true,  $false, $true),  # /VERYSILENT /UPDATE: --after-update (#552)
            @($false, $false, $false, $false, $false), # wizard: the [Run] entry starts it
            @($false, $true,  $false, $false, $false),
            @($false, $false, $true,  $false, $false), # wizard /UPDATE: the [Run] entry starts it
            @($false, $true,  $true,  $false, $false),
            @($true,  $false, $false, $true,  $false), # /SERVICEUPDATE: the service starts it
            @($true,  $true,  $false, $true,  $false),
            @($true,  $false, $true,  $true,  $false),
            @($true,  $true,  $true,  $true,  $false),
            @($false, $false, $false, $true,  $false),
            @($false, $true,  $false, $true,  $false),
            @($false, $false, $true,  $true,  $false),
            @($false, $true,  $true,  $true,  $false)
        )
        foreach ($r in $rows) {
            $got = & $decide $r[0] $r[1] $r[2] $r[3]
            Assert-True ($got -eq $r[4]) "SilentRun=$($r[0]) VerySilent=$($r[1]) UpdateRun=$($r[2]) ServiceUpdateRun=$($r[3]): expected $($r[4]), got $got"
        }
        Assert-True (& $decide $true $true $true $false) 'a /VERYSILENT /UPDATE run must relaunch the tray (#552)'
        Assert-True (-not (& $decide $true $true $false $false)) 'a plain /VERYSILENT run must still start nothing'
        Assert-True (-not (& $decide $true $true $true $true)) '/SERVICEUPDATE must never relaunch it here'
    }
    Test-Case 'iss: /SERVICEUPDATE skips the per-user script and both tray relaunches, and still counts the run ok (#43)' {
        Assert-True ($iss -match "(?s)function IsServiceUpdateRun: Boolean;.*?Uppercase\(ParamStr\(I\)\) = '/SERVICEUPDATE'") 'IsServiceUpdateRun reads /SERVICEUPDATE'
        Assert-True ($iss -match "(?s)if not IsServiceUpdateRun then\s+begin\s+WizardForm\.StatusLabel\.Caption := 'Setting up canvas-rgb for your account\.\.\.';.*?setup-user\.ps1'\), Args, True.*?FScriptsOk := True;") 'setup-user.ps1 only runs when it is not a service update, and FScriptsOk is set either way'
        Assert-True ($iss -match 'ShouldLaunchTrayOnFinish\(WizardSilent, IsVerySilent, IsUpdateRun, IsServiceUpdateRun\)') 'the CurStepChanged relaunch skips a service update'
        Assert-True ($iss -match "\(not Ok\) and FileExists\(Exe\) and \(not IsServiceUpdateRun\)") 'the DeinitializeSetup relaunch skips a service update'
        $a = $iss.IndexOf('procedure DeinitializeSetup;')
        $body = $iss.Substring($a, $iss.IndexOf('// ---- uninstall') - $a)
        Assert-True ($body -match 'if not IsUpdateRun then Exit;' -and $body.Contains('update-result.json')) 'update-result.json is still written (the guard is /UPDATE, not /SERVICEUPDATE)'
    }
    Test-Case 'scripts that run as SYSTEM call sc.exe by absolute path, never by a name PATH could resolve (#43)' {
        foreach ($f in 'setup-elevated.ps1', 'uninstall-elevated.ps1', 'lib.ps1') {
            $t = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot "..\$f"))
            Assert-True ($t -notmatch '(?m)^\s*&\s+sc\.exe ') "$f must not call a bare sc.exe"
        }
        # The one place that calls sc.exe resolves it under SystemRoot.
        $lib = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\lib.ps1'))
        Assert-True ($lib.Contains('Join-Path $env:SystemRoot ' + [char]39 + 'System32\sc.exe' + [char]39)) 'lib.ps1 resolves sc.exe under SystemRoot'
        # The uninstall script goes through that helper, so it never names sc.exe itself.
        $un = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\uninstall-elevated.ps1'))
        Assert-True ($un.Contains('Remove-CanvasRgbService')) 'the uninstall script deletes the service through the helper'
    }
    Test-Case 'iss: a failed /SERVICEUPDATE goes to the restart decision so something can finish the update (#43, #950)' {
        $a = $iss.IndexOf('procedure DeinitializeSetup;')
        $body = $iss.Substring($a, $iss.IndexOf('// ---- uninstall') - $a)
        Assert-True ($body -match '\(Note = ''''\) or IsServiceUpdateRun') 'a service update always asks, whatever the stop step noted'
        Assert-True (-not $iss.Contains('CheckForMutexes') -and -not $iss.Contains('CreateMutex') -and -not $iss.Contains('FBlocked')) 'no Global named mutex: any standard user could create it and block every install'
    }
    Test-Case 'iss: /UPDATE writes update-result.json on every exit and starts the tray again after a failure' {
        $a = $iss.IndexOf('procedure DeinitializeSetup;')
        Assert-True ($a -gt 0) 'DeinitializeSetup exists'
        $body = $iss.Substring($a, $iss.IndexOf('// ---- uninstall') - $a)
        Assert-True ($body -match 'if not IsUpdateRun then Exit;') 'only for /UPDATE'
        $je = $iss.Substring($iss.IndexOf('function JsonEscape'), 700)
        $w = $iss.IndexOf('procedure WriteUpdateResult')
        $write = if ($w -ge 0) { $iss.Substring($w, $iss.IndexOf('end;', $w) - $w) } else { '' }
        Assert-True ($body -match 'WriteUpdateResult\(Ok, Msg\)') 'the end of setup writes the result'
        Assert-True ($je.Contains('N < 32') -and $je.Contains("'\u00'")) 'JsonEscape writes every control character below 0x20 as \u00XX'
        Assert-True ($write.Contains('SaveStringsToUTF8FileWithoutBOM(ExpandConstant(''{app}\update-result.json'')') -and -not $write.Contains('SaveStringToFile')) 'the result is written as UTF-8 without a BOM (SaveStringToFile writes an AnsiString)'
        foreach ($n in '"version":"{#AppVersion}"', '"ok":', '"message":"', 'update-result.json') { Assert-True ($write.Contains($n)) "result file has $n" }
        foreach ($n in 'FPrepError', 'FFailText') { Assert-True ($body.Contains($n)) "the message uses $n" }
        Assert-True ($body -match "(?s)\(not Ok\) and FileExists\(Exe\).*?'--after-update'") 'a failure relaunches the tray quietly'
        Assert-True ($iss -match 'Type: files; Name: "\{app\}\\update-result\.json"') 'uninstall removes the file'
        Assert-True ($iss.IndexOf('DeleteFile(ExpandConstant(''{app}\update-result.json''))') -gt 0) 'a finished run by hand deletes the result'
        foreach ($m in 'FPrepError := Text;') { Assert-True ($iss.Contains($m)) "PrepareToInstall failures are remembered ($m)" }
        $p = $iss.IndexOf('function PrepareToInstall'); $q = $iss.IndexOf('procedure CurStepChanged')
        $prep = $iss.Substring($p, $q - $p)
        Assert-True ((([regex]::Matches((Get-IssReleased $prep), 'Result := PrepFail\(')).Count) -eq 6) 'all six PrepareToInstall failures go through PrepFail (install folder #46, Visual C++ runtime #1098)'
        Assert-True (-not ($prep -match "Result := '[^']")) 'no failure bypasses PrepFail'
    }
    Test-Case 'iss and tray agree on the installer switches (no /SUPPRESSMSGBOXES: the failure page must show)' {
        $rs = Get-Content -LiteralPath (Join-Path $instDir '..\crates\canvas-client\src\launch.rs') -Raw
        Assert-True ($rs.Contains('INSTALLER_ARGS: &str = "/SILENT /NORESTART /UPDATE"')) 'tray passes /SILENT /NORESTART /UPDATE'
        Assert-True ($rs -notmatch 'SUPPRESSMSGBOXES"') 'no /SUPPRESSMSGBOXES in the args'
        # The tray and `canvas-rgb rollback` both start Setup with that line (#1108).
        foreach ($f in 'app\src-tauri\src\update\mod.rs', 'crates\canvas-client\src\rollback.rs') {
            Assert-True ((Get-Content -LiteralPath (Join-Path $instDir "..\$f") -Raw).Contains('start_non_elevated(path, launch::INSTALLER_ARGS)')) "$f uses it"
        }
    }
    Test-Case 'iss: InitializeUninstall treats elevated exit 2 as "carry on" (the service is already gone) and every other non-zero as an abort' {
        $m = [regex]::Match($iss, 'function InitializeUninstall[\s\S]*?\nend;')
        Assert-True $m.Success 'InitializeUninstall not found'
        $b = $m.Value
        Assert-True ($b -match 'Ran and \(Code = 2\)') 'exit 2 must be handled as its own branch'
        Assert-True ($b -match 'except') 'the message for exit 2 must say what was not restored'
        $i2 = $b.IndexOf('Code = 2'); $iFail = $b.IndexOf('(not Ran) or (Code <> 0)')
        Assert-True ($i2 -ge 0 -and $iFail -gt $i2) 'the abort branch must come after the exit 2 branch'
        $iFalse = $b.IndexOf('Result := False', $iFail)
        Assert-True ($iFalse -gt $iFail) 'every other non-zero code (and a failed launch) must still abort'
        Assert-True (-not $b.Substring($i2, $iFail - $i2).Contains('Result := False')) 'the exit 2 branch must not abort the uninstall'
    }

    Test-Case 'a released Setup has no way to be told to fail: every /FAIL read is inside #ifdef TestFailures (#1100)' {
        $released = Get-IssReleased $iss
        Assert-True ($released -notmatch "FailAt|GetParam\('FAIL'|canvas-rgb-missing-on-purpose") 'left in a released build'
        Assert-True ($iss -notmatch '(?m)^\s*#define\s+TestFailures\b') 'the script never defines it itself'
        foreach ($w in 'release.yml', 'test-build.yml') {
            $y = Get-Content -LiteralPath (Join-Path $instDir "..\.github\workflows\$w") -Raw
            Assert-True ($y -notmatch 'TestFailures') "$w must not build one"
        }
    }
    Test-Case 'a test build can fail at each of the four points, and is named so (#1100)' {
        $code = Remove-IssComments $iss.Substring($iss.IndexOf('[Code]'))
        foreach ($p in "'prepare'", "'elev' + 'ated'", "'user'") { Assert-True ($code.Contains("FailAt($p)")) "no $p" }
        Assert-True ($iss -match "canvas-rgbd\.exe[^\r\n]*\r?\n#ifdef TestFailures\r?\n[\s\S]*?canvas-rgb-missing-on-purpose[^\r\n]*external[^\r\n]*Check: FailAt\('copy'\)") 'copy: fails after the first file'
        $p = Get-IssFunction 'function PrepareToInstall'
        Assert-True ($p.IndexOf("FailAt('prepare')") -gt $p.IndexOf('FStoppedRunningService := StoppedRunningService()')) 'prepare: after the stop step'
        Assert-True ($iss -match '(?m)^#ifdef TestFailures\r?\nOutputBaseFilename=canvas-rgb-setup-\{#AppVersion\}-test-failures') 'its own file name'
        $b = Get-Content -LiteralPath (Join-Path $instDir '..\tools\build-installer.ps1') -Raw
        Assert-True ($b -match '\[switch\]\$TestFailures' -and $b -match "if \(\`$TestFailures\) \{[^}]*'/DTestFailures'") 'build-installer.ps1 -TestFailures'
    }

    Test-Case 'the installer build refuses a program without the canvas-rgb name and version (#1110)' {
        function New-Exe($Name, $Product, $Ver) {
            $p = Join-Path $dir $Name
            Add-Type -OutputAssembly $p -OutputType ConsoleApplication -TypeDefinition @"
[assembly: System.Reflection.AssemblyProduct("$Product")]
[assembly: System.Reflection.AssemblyInformationalVersion("$Ver")]
public static class P$([guid]::NewGuid().ToString('N')) { public static void Main() { } }
"@
            return $p
        }
        $good = New-Exe 'good.exe' 'canvas-rgb' '1.2.3'
        $bare = Join-Path $dir 'bare.exe'; Set-Content -LiteralPath $bare -Value 'no resource'
        Assert-Equal @(Get-ProgramVersionProblems -Paths $good -Version '1.2.3').Count 0
        foreach ($bad in $bare, (New-Exe 'name.exe' 'canvas-daemon' '1.2.3'), (New-Exe 'old.exe' 'canvas-rgb' '1.2.2')) {
            $found = @(Get-ProgramVersionProblems -Paths $good, $bad -Version '1.2.3')
            Assert-Equal $found.Count 1 "$bad : $found"
            Assert-True ($found[0].StartsWith((Split-Path -Leaf $bad))) "names the file: $found"
        }
        $b = Get-Content -LiteralPath (Join-Path $instDir '..\tools\build-installer.ps1') -Raw
        Assert-True ($b -match 'Get-ProgramVersionProblems -Paths[\s\S]*?throw[\s\S]*?ISCC') 'checked after staging, before Setup is packed'
        # The two gate lines of the build themselves, run: a problem must stop the build.
        $gate = [regex]::Match($b, '(?m)^\$unnamed = .*\r?\n.*$').Value
        Assert-True ($gate.Contains('$unnamed.Count')) "found the gate: $gate"
        function Get-ProgramVersionProblems { param($Paths, $Version) 'canvas-rgb.exe has no name' }
        $exes = 'canvas-rgb.exe'; $version = '1.2.3'
        Assert-Throws { & ([scriptblock]::Create($gate)) } 'programs without the name and version'
    }

    Test-Case 'iss: every payload script the [Code] section runs is a [Files] source' {
        foreach ($f in 'setup-elevated.ps1', 'setup-user.ps1', 'uninstall-elevated.ps1', 'uninstall-user.ps1', 'stop-canvas.ps1', 'fetch-openrgb.ps1', 'install-vcredist.ps1', 'preflight.ps1', 'lib.ps1', 'openrgb.lock.json') {
            Assert-True (Test-Path -LiteralPath (Join-Path $instDir $f)) "$f missing from installer\"
        }
        Assert-True ($iss -match 'installer\\\*";\s+DestDir: "\{app\}\\installer"') 'installer\* goes to {app}\installer'
    }
}
finally { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }

Complete-Tests 'Payload'
