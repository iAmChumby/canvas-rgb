$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# #1099: a failed setup keeps its logs and can make a report. Temp folders and fake names only.
$instDir = Join-Path $PSScriptRoot '..'
$errorLine = 'SETUP FAILED: sc.exe create exit code 1072 (version 0.25.1 at 12:34:56)'

# Every way the planted values can be written in a log.
$fixture = @(
    $errorLine
    'log: C:\Users\Jane Doe\AppData\Local\Temp\is-ABC.tmp\x.log'
    'forward: c:/users/jane doe/Desktop/a.txt'
    'json: {"path":"C:\\Users\\Jane Doe\\AppData"}'
    'upper: C:\USERS\JANE DOE\x'
    'short: C:\Users\JANEDO~1\x'
    'other account: C:\Users\Bob (work) [1]+\x'
    'user JANE DOE on desk-42 / DESK-42, mail Jane.Doe@Example.com'
    'ip 192.168.1.20 and fe80::1c2d:3e4f:5a6b:7c8d mac 0A-1B-2C-3D-4E-5F'
    'sid S-1-5-21-1111111111-2222222222-3333333333-1001 and S-1-12-1-12345-67890-11111-22222'
    'device \\?\hid#vid_0951&pid_16a4#7&1a2b3c&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}'
    'instance USB\VID_2DC8&PID_6012\SERIAL12345 json USB\\VID_2DC8&PID_6012\\SERIAL99999'
    'share \\NAS-OF-JANE\private'
) -join "`r`n"
$private = 'Jane', 'Doe', 'JANEDO~1', 'Bob (work)', 'DESK-42', 'example.com', '192.168.1.20', '7c8d', '0A-1B-2C', '1111111111', '12345-67890', 'hid#vid', 'SERIAL12345', 'SERIAL99999', 'NAS-OF-JANE'

Test-Case 'the scrubber leaves no planted name, address, id or device, and keeps the error line' {
    $out = ConvertTo-ScrubbedText -Text $fixture -Names 'Jane Doe', 'DESK-42', 'Bob (work) [1]+', 'Jane'
    foreach ($p in $private) { Assert-True ($out.IndexOf($p, [StringComparison]::OrdinalIgnoreCase) -lt 0) "[$p] survived:`n$out" }
    Assert-True ($out.Contains($errorLine)) $out
}

Test-Case 'a profile path of a name nobody listed is still scrubbed' {
    $out = ConvertTo-ScrubbedText -Text "C:\Users\Zed Q\a and /c/Users/Zed Q/b and C:\\Users\\Zed Q\\c" -Names @()
    Assert-True (-not $out.Contains('Zed')) $out
}

Test-Case 'what a reader needs stays: loopback, well-known SIDs, our pipe, install paths, part of a word' {
    $keep = 'listen 127.0.0.1:9430 owner S-1-5-18 S-1-5-32-544 pipe \\.\pipe\canvas-rgb-svc dir C:\Program Files (x86)\canvas-rgb json C:\\Program Files (x86)\\canvas-rgb Administrators'
    Assert-Equal (ConvertTo-ScrubbedText -Text $keep -Names 'Admin') $keep
}

Test-Case 'the report is one scrubbed file, and the form address carries only version and code' {
    $d = New-TestDir
    try {
        $logs = Join-Path $d 'logs'; New-Item -ItemType Directory -Path $logs | Out-Null
        [IO.File]::WriteAllText((Join-Path $logs 'canvas-rgb-prepare.log'), "$fixture`r`nme: $env:USERNAME on $env:COMPUTERNAME in $env:USERPROFILE")
        # As the person's own run, also where the tests run as administrator (GitHub's runners do).
        Copy-Item -LiteralPath (Join-Path $instDir 'setup-report.ps1'), (Join-Path $instDir 'lib.ps1') -Destination $d
        Add-Content -LiteralPath (Join-Path $d 'lib.ps1') -Value "`r`nfunction Test-IsAdmin { `$false }"
        $out = & powershell.exe -NoProfile -File (Join-Path $d 'setup-report.ps1') -LogDir $logs -OutDir (Join-Path $d 'out') -Version '9.9.9' -Code 10 | Out-String
        Assert-Equal $LASTEXITCODE 0 $out
        Assert-True ($out.Contains('https://github.com/iAmChumby/canvas-rgb/issues/new?template=setup_report.yml&version=9.9.9&code=10')) $out
        Assert-Equal (@(Get-ChildItem (Join-Path $d 'out')).Name -join ',') 'setup-report.txt'
        $t = [IO.File]::ReadAllText((Join-Path $d 'out\setup-report.txt'))
        Assert-True ($t.Contains($errorLine) -and $t.Contains('canvas-rgb-prepare.log')) $t
        foreach ($p in @('192.168.1.20', 'Users\Jane', 'SERIAL12345', $env:COMPUTERNAME, "Users\$env:USERNAME", "me: $env:USERNAME")) {
            Assert-True ($t.IndexOf($p, [StringComparison]::OrdinalIgnoreCase) -lt 0) "[$p] survived"
        }
    } finally { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
}

Test-Case 'the logs are kept in the protected folder, even the one Setup still has open' {
    $d = New-TestDir
    try {
        $tmp = Join-Path $d 'tmp'; $home2 = Join-Path $d 'home'; $scripts = Join-Path $d 'scripts'
        New-Item -ItemType Directory -Path $tmp, $scripts, (Join-Path $home2 'logs\setup') | Out-Null
        Set-Content -LiteralPath (Join-Path $home2 'logs\setup\canvas-rgb-old.log') -Value 'from an earlier failure'
        Set-Content -LiteralPath (Join-Path $tmp 'canvas-rgb-prepare.log') -Value 'prepare'
        Set-Content -LiteralPath (Join-Path $tmp 'other.txt') -Value 'no'
        Copy-Item -LiteralPath (Join-Path $instDir 'setup-report.ps1'), (Join-Path $instDir 'lib.ps1') -Destination $scripts
        # The owner checks need an elevated owner, which a test must not have.
        Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value "function Initialize-MachineHome { param(`$Path, `$LogFile) Add-Content '$d\made.txt' `$Path }`r`nfunction Assert-MachineHomeSafe { param(`$Path) Add-Content '$d\checked.txt' `$Path }"
        $setupLog = Join-Path $d 'Setup Log 2026.txt'
        $held = [IO.File]::Open($setupLog, 'Create', 'Write', 'ReadWrite')
        try {
            $bytes = [Text.Encoding]::UTF8.GetBytes('inno says'); $held.Write($bytes, 0, $bytes.Length); $held.Flush()
            $out = & powershell.exe -NoProfile -File (Join-Path $scripts 'setup-report.ps1') -Collect -LogDir $tmp -SetupLog $setupLog -MachineHome $home2 2>&1 | Out-String
        } finally { $held.Dispose() }
        Assert-Equal $LASTEXITCODE 0 $out
        Assert-Equal ((Get-ChildItem (Join-Path $home2 'logs\setup')).Name | Sort-Object) 'canvas-rgb-prepare.log setup.log'
        Assert-Equal ([IO.File]::ReadAllText((Join-Path $home2 'logs\setup\setup.log'))) 'inno says'
        Assert-Equal ((Get-ChildItem (Join-Path $home2 'setup-report')).Name | Sort-Object) 'lib.ps1 setup-report.ps1'
        Assert-Equal (Get-Content "$d\made.txt") $home2 'the folder is made by the helper that protects it'
        Assert-Equal @(Get-Content "$d\checked.txt").Count 3 'each folder under it is checked for a junction or a foreign owner'
    } finally { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
}

# The copy is made as administrator into a folder every account can read (CWE-59, CWE-200).
Test-Case 'a log folder that is a link is not copied from' {
    $d = New-TestDir
    try {
        $secret = Join-Path $d 'secret'; $tmp = Join-Path $d 'tmp'; $home2 = Join-Path $d 'home'; $scripts = Join-Path $d 'scripts'
        New-Item -ItemType Directory -Path $secret, $scripts | Out-Null
        Set-Content -LiteralPath (Join-Path $secret 'canvas-rgb-secret.log') -Value 'not yours'
        & cmd.exe /c mklink /J $tmp $secret | Out-Null
        Copy-Item -LiteralPath (Join-Path $instDir 'setup-report.ps1'), (Join-Path $instDir 'lib.ps1') -Destination $scripts
        Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value "function Initialize-MachineHome { param(`$Path, `$LogFile) }`r`nfunction Assert-MachineHomeSafe { param(`$Path) }"
        $out = & powershell.exe -NoProfile -File (Join-Path $scripts 'setup-report.ps1') -Collect -LogDir $tmp -SetupLog (Join-Path $tmp 'canvas-rgb-secret.log') -MachineHome $home2 2>&1 | Out-String
        Assert-Equal $LASTEXITCODE 0 $out
        Assert-Equal @(Get-ChildItem (Join-Path $home2 'logs\setup')).Count 0 'copied through a junction'
        [IO.Directory]::Delete($tmp)
    } finally { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
}

Test-Case 'a company folder of OneDrive is scrubbed, in a path and in JSON' {
    $out = ConvertTo-ScrubbedText -Text "C:\Users\Jane Doe\OneDrive - Acme Widgets\a`r`nC:\\Users\\Jane Doe\\OneDrive - Acme Widgets\\b`r`nD:\OneDrive - Acme Widgets" -Names 'Jane Doe'
    Assert-True (-not $out.Contains('Acme')) $out
    Assert-True ($out.Contains('OneDrive - <company>\a')) $out
}

Test-Case 'a network path is hidden whole' {
    foreach ($f in '\\srv\jane.doe$', '\\srv\jane.doe$\setup.exe', "\\srv\Jane's Files\x", '\\srv\Bob Acme Payroll\x', '\\srv\share\Jane Doe\file', '"\\\\srv\\share\\Jane Doe\\file"', '\\srv\a\OneDrive - Acme\b') {
        $out = ConvertTo-ScrubbedText -Text "open $f" -Names 'Jane', 'Bob', 'Jane Doe'
        Assert-True ($out -match '^open "?\\{2,4}<server>\\{1,2}<share>"?$') "[$f] left: $out"
    }
    $out = ConvertTo-ScrubbedText -Text 'cannot read \\srv\share\Jane Doe\file: Access is denied' -Names @()
    Assert-Equal $out 'cannot read \\<server>\<share>: Access is denied'
}

Test-Case 'no server or share name of a network path survives, in any way it is written' {
    $forms = '[\\srv2\shr2]', '<\\srv3\shr3>', 'dir:\\srv4\shr4', ',\\srv5\shr5', '//fileserver01/shr6/x', '\\srv7\jane.doe$\setup.exe',
             '"\\\\srv8\\shr8\\f"', '\\10.1.2.3\shr9\f', 'share is \\srv10', 'to=\\srv11\My shr11\f', 'file://srv12/shr12/x', '(\\srv13\shr13)', '\\DESK-42\shr14'
    foreach ($f in $forms) {
        $out = ConvertTo-ScrubbedText -Text "open $f failed" -Names 'DESK-42'
        Assert-True ($out -notmatch 'srv\d|shr\d|jane\.doe|fileserver01|DESK-42|My shr') "[$f] left: $out"
    }
    $keep = 'dir C:\\Program Files (x86)\\canvas-rgb and C:\\Users\\Public\\x pipe \\.\pipe\canvas-rgb-svc see https://github.com/iAmChumby/canvas-rgb // a note'
    Assert-Equal (ConvertTo-ScrubbedText -Text $keep -Names @()) $keep
}

Test-Case 'a user name and password inside any address are removed' {
    foreach ($u in 'http://jdoe:S3cret!pw@10.1.2.3:8080', 'https://jdoe:S3cret!pw@proxy.corp.local:8080', 'socks5://jdoe@proxy:1080', '{"proxy":"http:\/\/jdoe:S3cret!pw@proxy:8080"}', 'http://jdoe:p@ss@proxy/x') {
        $out = ConvertTo-ScrubbedText -Text "proxy $u refused" -Names @()
        Assert-True ($out -notmatch 'jdoe|S3cret|p@ss|ss@') "[$u] -> $out"
        Assert-True ($out.Contains('refused')) $out
    }
}

Test-Case 'file versions stay readable beside real addresses that go' {
    $in = 'Version of our file: 0.25.2.0 from 192.168.1.20; Version of existing file: 14.0.0.0; FileVersion: 1.2.3.4 ProductVersion=10.0.19041.1 version 6.2.1.0 server 10.0.0.5'
    $out = ConvertTo-ScrubbedText -Text $in -Names @()
    foreach ($v in '0.25.2.0', '14.0.0.0', '1.2.3.4', '6.2.1.0') { Assert-True ($out.Contains($v)) "lost $v`: $out" }
    Assert-True (-not $out.Contains('192.168.1.20') -and -not $out.Contains('10.0.0.5')) $out
}

# Runs setup-report.ps1 -Open with the elevation, the shell and every program start replaced.
function Invoke-OpenSandbox([bool]$Admin, [bool]$Shell, [bool]$NoBrowser = $false) {
    $d = New-TestDir
    $logs = Join-Path $d 'logs'; New-Item -ItemType Directory -Path $logs | Out-Null
    Set-Content -LiteralPath (Join-Path $logs 'canvas-rgb-x.log') -Value 'x'
    Copy-Item -LiteralPath (Join-Path $instDir 'setup-report.ps1'), (Join-Path $instDir 'lib.ps1') -Destination $d
    Add-Content -LiteralPath (Join-Path $d 'lib.ps1') -Value @"
function Test-IsAdmin { `$$Admin }
function Test-SessionShell { `$$Shell }
function Start-Process { param([string]`$FilePath, `$ArgumentList) if (`$$NoBrowser -and "`$FilePath `$ArgumentList" -match 'https://|\.url') { throw 'no program opens this' }; Add-Content '$d\started.txt' "`$FilePath `$ArgumentList" }
"@
    & powershell.exe -NoProfile -File (Join-Path $d 'setup-report.ps1') -LogDir $logs -OutDir (Join-Path $d 'out') -Version '1.0' -Code 7 -Open | Out-Null
    $code = $LASTEXITCODE
    $mine = Join-Path $d 'canvas-rgb setup report'
    $out = Join-Path $d 'out'
    $r = @{ Code = $code; Started = @(if (Test-Path "$d\started.txt") { Get-Content "$d\started.txt" })
        Link = [string](Get-ChildItem $d -Recurse -Filter '*.url' | Get-Content -Raw)
        Mine = @(Get-ChildItem $mine -ErrorAction SilentlyContinue).Name -join ','
        Out = @(Get-ChildItem $out -ErrorAction SilentlyContinue).Name -join ','; Folder = $mine }
    Remove-Item -LiteralPath $d -Recurse -Force
    return $r
}

Test-Case 'the form opens as the person; from an administrator program only the shell opens it, or the address is shown' {
    $plain = Invoke-OpenSandbox $false $true
    Assert-Equal $plain.Code 0
    Assert-True (@($plain.Started | Where-Object { $_ -like 'https://*' }).Count -eq 1) ($plain.Started -join '; ')
    $raised = Invoke-OpenSandbox $true $true
    Assert-Equal $raised.Code 0
    Assert-True (@($raised.Started | Where-Object { $_ -like 'https://*' }).Count -eq 0) "a browser started elevated: $($raised.Started)"
    Assert-True (@($raised.Started | Where-Object { $_ -like 'explorer.exe *.url"' }).Count -eq 1) ($raised.Started -join '; ')
    Assert-True ($raised.Link -match 'URL=https://github\.com/iAmChumby/canvas-rgb/issues/new\?template=setup_report\.yml&version=1\.0&code=7') $raised.Link
    $none = Invoke-OpenSandbox $true $false
    Assert-Equal $none.Code 3 'no shell to open it through'
    Assert-True (@($none.Started | Where-Object { $_ -match 'https://|\.url' }).Count -eq 0) ($none.Started -join '; ')
    $o = Get-IssFunction 'procedure OfferSetupReport'
    Assert-True ($o -match 'Code = 3\) then[\s\S]*?https://github\.com/iAmChumby/canvas-rgb/issues/new\?template=setup_report\.yml&version=\{#AppVersion\}&code=') 'the address is shown as text'
}

# A link planted on the Desktop would be followed by an administrator's write (CWE-59).
Test-Case 'an elevated run writes nothing into a folder the person can change, only beside itself' {
    $raised = Invoke-OpenSandbox $true $true
    Assert-Equal $raised.Out '' 'the folder that was asked for'
    Assert-Equal $raised.Mine 'Open the report form.url,setup-report.txt'
    # By the end of the path: the temp folder can have a short name here and its long one there.
    $end = Join-Path (Split-Path -Leaf (Split-Path -Parent $raised.Folder)) 'canvas-rgb setup report'
    Assert-True (@($raised.Started | Where-Object { $_ -like ('explorer.exe "*\' + $end + '"') }).Count -eq 1) ($raised.Started -join '; ')
    $plain = Invoke-OpenSandbox $false $true
    Assert-Equal $plain.Out 'setup-report.txt'
    $o = Get-IssFunction 'procedure OfferSetupReport'
    Assert-True ($o.Contains("Home + '\setup-report\canvas-rgb setup report")) 'the message for an elevated run names that folder'
}

Test-Case 'the form says what can remain' {
    $y = [IO.File]::ReadAllText((Join-Path $instDir '..\.github\ISSUE_TEMPLATE\setup_report.yml'))
    Assert-True ($y.Contains('Names of folders you made yourself can still be in it.')) $y
}

$iss = Get-Content -LiteralPath (Join-Path $instDir 'inno\canvas-rgb.iss') -Raw

Test-Case 'iss: the log is on, and a failed run keeps it; a Cancel in the wizard does neither' {
    Assert-True ($iss -match '(?m)^SetupLogging=yes') 'SetupLogging'
    Assert-True ($iss -match 'installer\\setup-report\.ps1";\s+DestDir: "\{tmp\}"; Flags: dontcopy') 'in [Files]'
    Assert-True ([IO.File]::ReadAllText((Join-Path $instDir '..\tools\build-installer.ps1')).Contains("'setup-report.ps1'")) 'in the payload'
    $f = Get-IssFunction 'procedure DeinitializeSetup'
    Assert-True ($f -match "Failed := \(not Ok\) and \(\(FFailText <> ''\) or \(FPrepError <> ''\) or FCopyStarted\)") "a real failure only: $f"
    Assert-True ($f -match 'if Failed then Kept := KeepSetupLogs') 'kept'
}

Test-Case 'iss: only a run someone is watching is asked about a report; an update run just says where the log is' {
    $f = Get-IssFunction 'procedure DeinitializeSetup'
    Assert-True ($f -match 'if Kept and \(not WizardSilent\) and \(not IsUpdateRun\) and \(not IsServiceUpdateRun\) then OfferSetupReport') "guard: $f"
    Assert-True ($f.Contains("if Kept then Msg := Msg + ' The log is in ' + '%ProgramData%\canvas-rgb\logs\setup' + '.';")) 'update message'
    $o = Get-IssFunction 'procedure OfferSetupReport'
    Assert-True ($o.Contains("'Setup did not finish. Make a report you can post on GitHub? Nothing is sent by itself.'")) 'the question'
    Assert-True ($o -match 'IDNO\) <> IDYES then Exit') '/SUPPRESSMSGBOXES answers No'
    Assert-True ($o -match "-Open', True, Code\)") 'as the person, not as administrator'
}

Test-Case 'the form asks for the file, says what was removed and that it can miss some' {
    $y = [IO.File]::ReadAllText((Join-Path $instDir '..\.github\ISSUE_TEMPLATE\setup_report.yml'))
    foreach ($n in 'id: version', 'id: code', 'What were you doing?', 'Motherboard', 'Drag setup-report.txt from the folder that opened into this box. Read it first: names and paths were removed by a program, and it can miss some.') {
        Assert-True ($y.Contains($n)) "lacks [$n]"
    }
}

# Run A on a clean PC: the finish page showed "[elevated] start" and cut off the reason below it.
Test-Case 'the shown reason starts at the last FAILED line, is capped, and points to the log' {
    $d = New-TestDir
    try {
        $log = Join-Path $d 'x.log'; $out = Join-Path $d 'r.txt'
        function Get-Shown([string[]]$Lines) {
            [IO.File]::WriteAllText($log, ($Lines -join "`r`n"), (New-Object Text.UTF8Encoding($false)))
            & powershell.exe -NoProfile -File (Join-Path $instDir 'log-reason.ps1') -LogFile $log -OutFile $out | Out-Null
            Assert-Equal $LASTEXITCODE 0
            return [IO.File]::ReadAllText($out)
        }
        $where = 'The whole log is kept in %ProgramData%\canvas-rgb\logs\setup.'
        $t = Get-Shown '[elevated] start', 'FAILED: an earlier one', 'step', "SETUP FAILED: the reason $([char]0xE9)", 'after 1', 'after 2', 'after 3', 'after 4', 'after 5'
        Assert-True ($t.StartsWith("SETUP FAILED: the reason $([char]0xE9)")) $t
        Assert-True ($t.Contains('after 3') -and -not $t.Contains('after 4') -and $t.EndsWith($where)) "four lines and the pointer: $t"
        $t = Get-Shown 'start', ('FAILED: ' + ('word ' * 600)), 'tail'
        Assert-True ($t.StartsWith('FAILED: word') -and $t.Length -lt 520 -and $t.EndsWith($where)) "a long reason is capped, not lost: $($t.Length)"
        $t = Get-Shown 'one', 'STOP: canvas-rgb will not install into this folder.', 'two'
        Assert-True ($t.StartsWith('STOP: ')) $t
        $t = Get-Shown 'a', 'b', 'c', 'd', 'e', 'f'
        Assert-True ($t.StartsWith('c') -and $t.Contains('f')) "no reason line: the last four: $t"
    } finally { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
    $r = Get-IssFunction 'function LogReason'
    Assert-True ($r -match "log-reason\.ps1'\)[\s\S]*?LoadStringFromFile\(OutPath, Text\)[\s\S]*?Result := Utf8Decode\(Text\)") "Setup shows what that script wrote: $r"
    Assert-True ($r -notmatch 'LogTail') 'and never the uncapped end of a log'
    Assert-True ($iss -match 'installer\\log-reason\.ps1";\s+DestDir: "\{tmp\}"; Flags: dontcopy') 'in [Files]'
    Assert-True ([IO.File]::ReadAllText((Join-Path $instDir '..\tools\build-installer.ps1')).Contains("'log-reason.ps1'")) 'in the payload'
    $code = Remove-IssComments $iss.Substring($iss.IndexOf('function PrepFail'), $iss.IndexOf('// ---- uninstall') - $iss.IndexOf('function PrepFail'))
    Assert-Equal ([regex]::Matches($code, 'LogReason\((Log|DirLog)\)').Count) 4 'preflight, folder check, stop step and elevated step'
    Assert-True ($code -notmatch 'LogTail\((Log|DirLog)\)') 'no setup message shows the plain end of a log'
}

Test-Case 'a cancelled or aborted copy reports Setup''s own exit code 5' {
    $o = Get-IssFunction 'procedure OfferSetupReport'
    Assert-True ($o -match "if FPrepError <> '' then FailCode := 7\s+else if CopyWasCancelled then FailCode := 5\s+else FailCode := 4;") $o
    $c = Get-IssFunction 'function CopyWasCancelled'
    Assert-True ($c.Contains("\logs\setup\setup.log") -and $c.Contains("Pos('User canceled the installation process.'")) "Inno's own words, in the kept log: $c"
}

Test-Case 'no message of a failed setup says nothing was changed, because the logs are kept' {
    $code = Remove-IssComments $iss.Substring($iss.IndexOf('function VcRuntimeFailure'), $iss.IndexOf('// ---- uninstall') - $iss.IndexOf('function VcRuntimeFailure'))
    Assert-True ($code -notmatch '(?i)nothing was changed') 'ProgramData is new after a failed first install'
}

# Two ways an empty folder the person already had could go.
Test-Case 'the note that Setup made the folder starts False on every try and is set in one place' {
    $all = Remove-IssComments $iss
    $sets = @([regex]::Matches($all, 'FMadeInstallDir\s*:=\s*([^;]+);') | ForEach-Object { $_.Groups[1].Value })
    Assert-Equal ($sets -join ' | ') "False | not DirExists(ExpandConstant('{app}'))"
    $prep = Get-IssFunction 'function PrepareToInstall'
    Assert-True ($prep -match "begin\s+FMadeInstallDir := False;\s+FPrepError := '';") 'before anything can fail'
}

# The elevated copy must not follow a file that is itself a link; making a real file link needs a
# privilege a test lacks, so the attribute reader is stubbed for that one file.
Test-Case 'a log file that is a link is not copied' {
    $d = New-TestDir
    try {
        $tmp = Join-Path $d 'tmp'; $home2 = Join-Path $d 'home'; $scripts = Join-Path $d 'scripts'
        New-Item -ItemType Directory -Path $tmp, $scripts | Out-Null
        Set-Content -LiteralPath (Join-Path $tmp 'canvas-rgb-linked.log') -Value 'not yours'
        Set-Content -LiteralPath (Join-Path $tmp 'canvas-rgb-plain.log') -Value 'mine'
        Copy-Item -LiteralPath (Join-Path $instDir 'setup-report.ps1'), (Join-Path $instDir 'lib.ps1') -Destination $scripts
        Add-Content -LiteralPath (Join-Path $scripts 'lib.ps1') -Value @'
function Initialize-MachineHome { param($Path, $LogFile) }
function Assert-MachineHomeSafe { param($Path) }
function Get-PathAttributesIfThere { param([string]$Path) if ($Path -like '*linked.log') { return [IO.FileAttributes]::ReparsePoint }; return [IO.File]::GetAttributes($Path) }
'@
        $out = & powershell.exe -NoProfile -File (Join-Path $scripts 'setup-report.ps1') -Collect -LogDir $tmp -MachineHome $home2 2>&1 | Out-String
        Assert-Equal $LASTEXITCODE 0 $out
        Assert-Equal (@(Get-ChildItem (Join-Path $home2 'logs\setup')).Name -join ',') 'canvas-rgb-plain.log'
    } finally { Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction SilentlyContinue }
}

Test-Case 'a browser that does not start: the report was made, and Setup says where and what to open' {
    $plain = Invoke-OpenSandbox $false $true $true
    Assert-Equal $plain.Code 4
    Assert-Equal $plain.Out 'setup-report.txt'
    $raised = Invoke-OpenSandbox $true $true $true
    Assert-Equal $raised.Code 3 'an elevated run has the message with the protected folder'
    $o = Get-IssFunction 'procedure OfferSetupReport'
    Assert-True ($o -match 'Code = 4\) then\s+SuppressibleMsgBox\(''The report was made[\s\S]*?your Desktop[\s\S]*?https://github\.com/iAmChumby/canvas-rgb/issues/new\?template=setup_report\.yml') $o
}

Test-Case 'the shell counts only when it belongs to the account Setup runs as' {
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $session = (Get-Process -Id $PID).SessionId
    function Get-CimInstance { param($ClassName, $Filter) [pscustomobject]@{ SessionId = $session } }
    function Invoke-CimMethod { param([Parameter(ValueFromPipeline = $true)]$InputObject, $MethodName) process { [pscustomobject]@{ Sid = $script:shellSid } } }
    $script:shellSid = $me
    Assert-True (Test-SessionShell) 'our own shell'
    $script:shellSid = 'S-1-5-21-9-9-9-1001'
    Assert-True (-not (Test-SessionShell)) 'another account: Setup then shows the folder and the address'
}

Test-Case 'the finish page grows to fit its text' {
    $f = Get-IssFunction 'procedure CurPageChanged'
    $g = Get-GuardedStatement $f 'if (CurPageID = wpFinished) and (FFailCode <> 0)'
    Assert-True ($g -match 'Caption := Restart \+ FFailText;\s+WizardForm\.FinishedLabel\.AdjustHeight') "else the text is cut at the default caption's height: $g"
    Assert-True ($f -match "if FRestartNeeded then Restart := 'Restart your PC to finish setting up canvas-rgb\.' \+ #13#10 \+ #13#10;") 'the restart sentence comes first, so it cannot be clipped'
}

Complete-Tests 'SetupReport'
