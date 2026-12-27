# canvas-rgb installer: shared functions. Dot-source this file; it changes nothing by itself.
# Windows PowerShell 5.1 compatible. Pure logic takes its inputs as parameters so the
# tests in installer\tests can run it against temp folders and fake strings.

$script:CanvasConst = @{
    AppName            = 'canvas-rgb'
    AppIdentifier      = 'com.chumby.canvas-rgb'
    ServiceName        = 'canvas-rgb-svc'
    ServiceDisplayName = 'canvas-rgb fan and lighting service'
    DaemonExe          = 'canvas-rgbd.exe'
    TrayExe            = 'canvas-rgb.exe'
    ServiceExe         = 'canvas-rgb-svc.exe'
    CliExe             = 'canvas-rgb-cli.exe'
    TokenFile          = 'api-token'
    TokenBytes         = 32
    SignalRgbProcess   = 'SignalRgb.exe'
    # The spine const says SignalRgbService, but this PC's service is named SignalRgb.Service
    # (exe SignalRgbService.exe). Both names are tried; the one that exists wins.
    SignalRgbService   = 'SignalRgb.Service'
    SignalRgbServiceNames = @('SignalRgb.Service', 'SignalRgbService')
    ApiPort            = 9430
    RunKeyDaemon       = 'canvas-rgbd'
    RunKeyTray         = 'canvas-rgb'
    RestoreFile        = 'signalrgb-restore.json'
    # Installed apps (Settings > Apps) and the Start menu, the Windows convention for an installed app.
    UninstallKey       = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\canvas-rgb'
    # The key the Inno Setup installer owns (AppId canvas-rgb; Inno always adds the _is1 suffix).
    InnoUninstallKey   = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\canvas-rgb_is1'
    DisplayName        = 'canvas-rgb'
    Publisher          = 'Luke Edwards'
    ProjectUrl         = 'https://github.com/iAmChumby/canvas-rgb'
    PawnIoLib          = 'PawnIOLib.dll'
    PawnIoModules      = @('LpcIO.bin', 'AMDFamily17.bin', 'IntelMSR.bin')
    PawnIoDriverKey    = 'HKLM:\SYSTEM\CurrentControlSet\Services\PawnIO'
    PawnIoUrl          = 'https://github.com/namazso/PawnIO'
    StartMenuShortcut  = 'canvas-rgb.lnk'
    UninstallerDir     = 'uninstall'
    MinFreeGb          = 50
    # Verbatim from the brief (security requirement): SYSTEM and Administrators full control,
    # Users read/execute (0x1200a9), inheritance blocked, owner SYSTEM.
    MachineHomeSddl    = 'O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)'
    LockRefusal        = "OpenRGB hash not recorded yet: run installer/pin-openrgb.ps1 once, then review the hash it records"
}

function Get-CanvasConst { return $script:CanvasConst }

# ---------------------------------------------------------------- output helpers

function Write-Step {
    param([string]$Text, [string]$LogFile)
    Write-Host $Text
    if ($LogFile) {
        try {
            # UTF-8 without a BOM. The Inno installer reads this log as UTF-8 (Utf8Decode), and a
            # BOM would show up in the message the person reads as three odd characters (#60).
            [System.IO.File]::AppendAllText($LogFile, $Text + [Environment]::NewLine, (New-Object System.Text.UTF8Encoding($false)))
        } catch { }
    }
}

function Test-IsAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $p = New-Object Security.Principal.WindowsPrincipal($id)
    return $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

# ---------------------------------------------------------------- Windows version (#1097)

# Windows 11 starts at build 22000. Split out so a test can say what build the PC has.
function Get-WindowsBuild { return [Environment]::OSVersion.Version.Build }

# $null on Windows 11; else the sentence setup shows. The .iss says the same words.
function Get-WindowsVersionRefusal {
    param([int]$Build)
    if ($Build -ge 22000) { return $null }
    return 'canvas-rgb needs Windows 11. This PC runs an older version of Windows, so nothing was installed or changed.'
}

# ---------------------------------------------------------------- ProgramData security

function Get-MachineHomeSddl { return $script:CanvasConst.MachineHomeSddl }

# Builds the DirectorySecurity for %ProgramData%\canvas-rgb from the SDDL. No disk access.
function New-MachineHomeSecurity {
    param([string]$Sddl = $script:CanvasConst.MachineHomeSddl)
    $sec = New-Object System.Security.AccessControl.DirectorySecurity
    $sec.SetSecurityDescriptorSddlForm($Sddl)
    return $sec
}

# SYSTEM (S-1-5-18) and Administrators (S-1-5-32-544) are the only acceptable owners.
function Test-OwnerSidAllowed {
    param([string]$Sid)
    return ($Sid -eq 'S-1-5-18' -or $Sid -eq 'S-1-5-32-544')
}

# The attributes of a path, or $null when it is not there. Only FileNotFound and
# DirectoryNotFound mean "not there": anything else (unreadable, illegal name, too long)
# fails with its own message, so a folder that is there but cannot be read is never
# mistaken for a missing one.
function Get-PathAttributesIfThere {
    param([string]$Path)
    try { return [System.IO.File]::GetAttributes($Path) }
    catch {
        $e = $_.Exception
        foreach ($x in @($e, $e.InnerException)) {
            if ($x -is [System.IO.FileNotFoundException] -or $x -is [System.IO.DirectoryNotFoundException]) { return $null }
        }
        throw "the path '$Path' could not be read ($($e.Message))."
    }
}

function Get-PathOwnerSid {
    param([string]$Path)
    $acl = Get-Acl -LiteralPath $Path
    $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier])
    return $owner.Value
}

# Plan-time check. Never deletes or takes over an existing folder; it stops with a message.
function Assert-MachineHomeSafe {
    param([string]$Path)
    if ($null -eq (Get-PathAttributesIfThere -Path $Path)) { return }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
        throw ("STOP: '$Path' is a junction or symbolic link. " +
               "The installer never follows, deletes or takes over it. Check it yourself and remove or fix it before you run setup again.")
    }
    $sid = Get-PathOwnerSid -Path $Path
    if (-not (Test-OwnerSidAllowed -Sid $sid)) {
        throw ("STOP: '$Path' already exists and is owned by $sid, not SYSTEM or Administrators. " +
               "The installer never deletes or takes over an existing folder. Check it yourself and remove or fix it before you run setup again.")
    }
}

# Creates the folder, then locks it down before anything is written inside it.
function Initialize-MachineHome {
    param([string]$Path, [string]$LogFile)
    Assert-MachineHomeSafe -Path $Path
    $sec = New-MachineHomeSecurity
    if (-not (Test-Path -LiteralPath $Path)) {
        # Created already protected, so there is no window where it carries ProgramData's
        # inherited (user-writable) ACL. If something else created it first, CreateDirectory
        # returns the existing folder, and the check below (before any ACL change) refuses it
        # when it isn't ours.
        try {
            [System.IO.Directory]::CreateDirectory($Path, $sec) | Out-Null
        } catch {
            $dsec = New-Object System.Security.AccessControl.DirectorySecurity
            $dsec.SetSecurityDescriptorSddlForm($script:CanvasConst.MachineHomeSddl, [System.Security.AccessControl.AccessControlSections]::Access)
            [System.IO.Directory]::CreateDirectory($Path, $dsec) | Out-Null
        }
    }
    # Check BEFORE changing any ACL: Set-Acl may rewrite the owner, so a check afterwards
    # could not tell our folder from one an attacker planted.
    Assert-MachineHomeSafe -Path $Path
    try {
        Set-Acl -LiteralPath $Path -AclObject $sec -ErrorAction Stop
        Write-Step "  ProgramData folder locked with the full SDDL (owner SYSTEM)." $LogFile
    } catch {
        # Setting the owner to SYSTEM needs SeRestorePrivilege; fall back to the DACL alone
        # (owner stays Administrators, which the safety rule also accepts).
        $dacl = New-Object System.Security.AccessControl.DirectorySecurity
        $dacl.SetSecurityDescriptorSddlForm($script:CanvasConst.MachineHomeSddl, [System.Security.AccessControl.AccessControlSections]::Access)
        Set-Acl -LiteralPath $Path -AclObject $dacl -ErrorAction Stop
        Write-Step "  ProgramData folder locked (DACL only; owner stays Administrators because: $($_.Exception.Message))." $LogFile
    }
}

# ---------------------------------------------------------------- PATH editing

function Split-PathList {
    param([string]$PathString)
    if ([string]::IsNullOrEmpty($PathString)) { return @() }
    return @($PathString.Split(';') | Where-Object { $_ -ne '' })
}

function ConvertTo-PathKey {
    param([string]$Entry)
    return $Entry.Trim().TrimEnd('\').ToLowerInvariant()
}

function Test-PathEntry {
    param([string]$PathString, [string]$Entry)
    $key = ConvertTo-PathKey $Entry
    foreach ($e in (Split-PathList $PathString)) {
        if ((ConvertTo-PathKey $e) -eq $key) { return $true }
    }
    return $false
}

function Add-PathEntry {
    param([string]$PathString, [string]$Entry)
    if (Test-PathEntry -PathString $PathString -Entry $Entry) { return $PathString }
    $parts = @(Split-PathList $PathString) + $Entry
    return ($parts -join ';')
}

function Remove-PathEntry {
    param([string]$PathString, [string]$Entry)
    $key = ConvertTo-PathKey $Entry
    $kept = @(Split-PathList $PathString | Where-Object { (ConvertTo-PathKey $_) -ne $key })
    return ($kept -join ';')
}

# ---------------------------------------------------------------- restore files (JSON)

# -KeepExisting: a second setup run must not overwrite the first record (it would record
# "Disabled" as the previous state). Returns $true when written, $false when kept.
function Write-RestoreFile {
    param([string]$Path, $Data, [switch]$KeepExisting)
    if ($KeepExisting -and (Test-Path -LiteralPath $Path)) { return $false }
    $dir = Split-Path -Parent $Path
    if ($dir -and -not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    $json = ConvertTo-Json -InputObject $Data -Depth 8
    [System.IO.File]::WriteAllText($Path, $json, (New-Object System.Text.UTF8Encoding($false)))
    return $true
}

function Read-RestoreFile {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    $text = [System.IO.File]::ReadAllText($Path)
    if ([string]::IsNullOrWhiteSpace($text)) { return $null }
    return (ConvertFrom-Json -InputObject $text)
}

# Read-RestoreFile behind the fail-closed check: a junction or symbolic link anywhere from the record up to the
# drive root is named and NOT followed (the read would follow it), and the record is never deleted. Throws on it.
function Read-RestoreFileSafe {
    param([string]$Path)
    $bad = Get-ReparseInChain -Path $Path
    if ($bad) {
        throw "STOP: '$bad' is a junction or symbolic link, so the restore record '$Path' was not read. It is never followed, deleted or changed. Check it yourself and remove or fix it."
    }
    return (Read-RestoreFile -Path $Path)
}

# ---------------------------------------------------------------- OpenRGB lock

# Returns @{ Ok; Message; Url; File; Sha256 }. Refuses while url or sha256 is UNSET or empty.
function Test-OpenRgbLock {
    param([string]$Path)
    $r = @{ Ok = $false; Message = ''; Url = ''; File = ''; Sha256 = '' }
    if (-not (Test-Path -LiteralPath $Path)) {
        $r.Message = "OpenRGB lock file missing: $Path"
        return $r
    }
    try {
        $lock = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText($Path))
    } catch {
        $r.Message = "OpenRGB lock file is not valid JSON: $Path"
        return $r
    }
    foreach ($k in 'url', 'file', 'sha256') {
        if (-not ($lock.PSObject.Properties.Name -contains $k)) {
            $r.Message = "OpenRGB lock file has no '$k' field: $Path"
            return $r
        }
    }
    $r.Url = [string]$lock.url
    $r.File = [string]$lock.file
    $r.Sha256 = [string]$lock.sha256
    if ([string]::IsNullOrWhiteSpace($r.Url) -or $r.Url -eq 'UNSET' -or
        [string]::IsNullOrWhiteSpace($r.Sha256) -or $r.Sha256 -eq 'UNSET') {
        $r.Message = $script:CanvasConst.LockRefusal
        return $r
    }
    if ($r.Sha256 -notmatch '^[0-9a-fA-F]{64}$') {
        $r.Message = "OpenRGB lock sha256 is not 64 hex characters: $Path"
        return $r
    }
    if ($r.Url -notmatch '^https://') {
        $r.Message = "OpenRGB lock url must be https: $Path"
        return $r
    }
    if ([string]::IsNullOrWhiteSpace($r.File) -or $r.File -match '[\\/]') {
        $r.Message = "OpenRGB lock file name is empty or contains a path separator: $Path"
        return $r
    }
    $r.Ok = $true
    return $r
}

function Get-FileSha256Hex {
    param([string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# ---------------------------------------------------------------- API token (G8/G9)

# 32 random bytes as 64 lowercase hex characters.
function New-ApiTokenString {
    $bytes = New-Object byte[] $script:CanvasConst.TokenBytes
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

# Puts the locked-down ACL on the token file: the current user and SYSTEM with full control, no
# inheritance. It is the same DACL the daemon checks and puts back on every start (#542), so an
# install never leaves a file the daemon then has to fix.
#
# Set-Acl cannot write a protected DACL over one that is already protected: it asks for
# SeSecurityPrivilege, which a plain user does not hold (measured on Windows PowerShell 5.1).
# The .NET setter writes the DACL on its own and can, so it is the one used here.
function Set-TokenFileAcl {
    param([string]$Path)
    $me = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $sec = New-Object System.Security.AccessControl.FileSecurity
    $sec.SetAccessRuleProtection($true, $false)
    $rule = New-Object System.Security.AccessControl.FileSystemAccessRule($me, 'FullControl', 'Allow')
    $sec.AddAccessRule($rule)
    $system = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')
    $sec.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($system, 'FullControl', 'Allow')))
    $item = Get-Item -LiteralPath $Path
    if ($item.PSObject.Methods.Name -contains 'SetAccessControl') {
        $item.SetAccessControl($sec)
    } elseif ($null -ne ([System.Management.Automation.PSTypeName]'System.IO.FileSystemAclExtensions').Type) {
        [System.IO.FileSystemAclExtensions]::SetAccessControl($item, $sec)
    } else {
        Set-Acl -LiteralPath $Path -AclObject $sec
    }
}

# Creates the token file only when it is missing. The ACL (current user and SYSTEM, no inheritance)
# is set on the empty file before the secret is written. Returns $true when created.
#
# A file that is already there keeps its token, and its ACL is put back to the locked-down one
# (#542): a token file that was copied in, restored from a backup or made by an older build must
# not stay readable by anyone else. The token is never rewritten.
function Initialize-ApiToken {
    param([string]$Path)
    if (Test-Path -LiteralPath $Path) {
        try { Set-TokenFileAcl -Path $Path }
        catch {
            throw "the API token file $Path is there, but its permissions could not be locked down to the current user and SYSTEM ($($_.Exception.Message)). Fix its permissions by hand, or delete the file so a new token is made. The token was not changed."
        }
        return $false
    }
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    [System.IO.File]::WriteAllBytes($Path, [byte[]]@())
    Set-TokenFileAcl -Path $Path
    [System.IO.File]::WriteAllText($Path, (New-ApiTokenString), (New-Object System.Text.ASCIIEncoding))
    return $true
}

# ---------------------------------------------------------------- service + shim

# One argument as a program's argv parser (CommandLineToArgvW) reads it back unchanged.
function ConvertTo-NativeArgument {
    param([string]$Value)
    if ($Value -and $Value -notmatch '[\s"]') { return $Value }
    # Backslashes count double in front of a quote, the closing one included.
    $v = [regex]::Replace($Value, '(\\*)"', '$1$1\"')
    $v = [regex]::Replace($v, '(\\+)$', '$1$1')
    return '"' + $v + '"'
}

# Runs a console program and returns its exit code and output lines. Windows PowerShell 5.1's own call operator
# drops the quotes inside an argument, so sc.exe would store a service path without them; here every argument
# arrives as it was given.
function Invoke-NativeProgram {
    param([string]$FilePath, [string[]]$ArgumentList)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = (@($ArgumentList | ForEach-Object { ConvertTo-NativeArgument $_ }) -join ' ')
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    # token: the caller's own; the elevated setup step runs sc.exe with its administrator token.
    $proc = [System.Diagnostics.Process]::Start($psi)
    try {
        $out = $proc.StandardOutput.ReadToEnd()
        $proc.WaitForExit()
        return @{ ExitCode = $proc.ExitCode; Lines = @($out -split '\r?\n' | Where-Object { $_ }) }
    } finally { $proc.Dispose() }
}

function Get-ServiceCreateArgs {
    param([string]$ServiceExePath)
    $c = $script:CanvasConst
    return @('create', $c.ServiceName, 'binPath=', ('"' + $ServiceExePath + '"'), 'start=', 'auto',
             'DisplayName=', $c.ServiceDisplayName)
}

# The update half of the same registration, with the same quoting: sc config rewrites the
# stored path, so a service registered without quotes by an older build is repaired here.
function Get-ServiceConfigArgs {
    param([string]$ServiceExePath)
    $c = $script:CanvasConst
    return @('config', $c.ServiceName, 'binPath=', ('"' + $ServiceExePath + '"'), 'start=', 'auto')
}

# Restart after 5 s on the first two failures and after a minute on later ones, so a service that
# keeps failing to start does not loop every few seconds; the failure count resets after a day (#926).
function Get-ServiceRecoveryArgs {
    return @('failure', $script:CanvasConst.ServiceName, 'reset=', '86400',
             'actions=', 'restart/5000/restart/5000/restart/60000')
}

# Run the recovery actions also when the service stops with a non-zero exit code (A-155):
# a failed start reports Stopped with exit 1, and without the flag the SCM ignores the
# configured actions for a clean-looking stop.
function Get-ServiceFailureFlagArgs {
    return @('failureflag', $script:CanvasConst.ServiceName, '1')
}

function Get-ShimContent {
    return '@"%~dp0..\canvas-rgb-cli.exe" %*' + "`r`n"
}

# ---------------------------------------------------------------- SignalRGB detection

# Pure matcher. $RunValues: hashtable name -> command line. $StartupFiles: file names or paths.
# $ServiceStartType: string or $null when the service is absent.
function Find-SignalRgbAutostart {
    param([hashtable]$RunValues = @{}, [string[]]$StartupFiles = @(), [string]$ServiceStartType = '', [string]$ServiceName = '')
    $runHits = @()
    foreach ($name in $RunValues.Keys) {
        $data = [string]$RunValues[$name]
        if ($name -match '(?i)^SignalRgb' -or $data -match '(?i)SignalRgb|VortxEngine') {
            $runHits += [pscustomobject]@{ name = $name; data = $data }
        }
    }
    # An empty Startup folder reaches here as $null, which still runs the filter once: skip empty entries.
    # Match only .lnk shortcuts, the only Startup items uninstall (Test-StartupRestoreEntry) restores.
    $startupHits = @($StartupFiles | Where-Object {
        $_ -and ((Split-Path -Leaf $_) -match '(?i)SignalRgb') -and ([System.IO.Path]::GetExtension($_) -ieq '.lnk')
    })
    # Anything else there with its name stays where it is, and the person is told.
    $left = @($StartupFiles | Where-Object { $_ -and ((Split-Path -Leaf $_) -match '(?i)SignalRgb') -and ($_ -notin $startupHits) })
    return [pscustomobject]@{
        RunValues        = @($runHits)
        StartupFiles     = $startupHits
        LeftFiles        = $left
        ServiceStartType = $ServiceStartType
        ServiceName      = $ServiceName
    }
}

# Read-only readers used by the real scripts.
function Get-RunValueTable {
    param([string]$KeyPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run')
    $t = @{}
    if (-not (Test-Path -LiteralPath $KeyPath)) { return $t }
    $item = Get-ItemProperty -LiteralPath $KeyPath
    foreach ($p in $item.PSObject.Properties) {
        if ($p.Name -like 'PS*') { continue }
        $t[$p.Name] = [string]$p.Value
    }
    return $t
}

function Get-UserStartupFiles {
    $dir = [Environment]::GetFolderPath('Startup')
    if (-not $dir -or -not (Test-Path -LiteralPath $dir)) { return @() }
    return @(Get-ChildItem -LiteralPath $dir -File | ForEach-Object { $_.FullName })
}

# Returns @{ Name; StartType } for the installed SignalRGB service, or $null when absent.
function Get-SignalRgbServiceInfo {
    foreach ($n in $script:CanvasConst.SignalRgbServiceNames) {
        $svc = Get-Service -Name $n -ErrorAction SilentlyContinue
        if ($svc) { return @{ Name = $svc.Name; StartType = [string]$svc.StartType } }
    }
    return $null
}

# ---------------------------------------------------------------- real user PATH (not used by tests)

# Edits HKCU\Environment\Path in place, keeping its REG_EXPAND_SZ type, then broadcasts the change.
function Set-UserPathEntry {
    param([string]$Entry, [switch]$Remove)
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $old = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($Remove) { $new = Remove-PathEntry -PathString $old -Entry $Entry }
        else { $new = Add-PathEntry -PathString $old -Entry $Entry }
        if ($new -ne $old) {
            $key.SetValue('Path', $new, [Microsoft.Win32.RegistryValueKind]::ExpandString)
            if (-not ('CanvasRgb.NativeEnv' -as [type])) {
                Add-Type -Namespace CanvasRgb -Name NativeEnv -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true, CharSet = System.Runtime.InteropServices.CharSet.Auto)]
public static extern System.IntPtr SendMessageTimeout(System.IntPtr hWnd, uint Msg, System.UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out System.UIntPtr lpdwResult);
'@
            }
            $res = [UIntPtr]::Zero
            [void][CanvasRgb.NativeEnv]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 2000, [ref]$res)
            return $true
        }
        return $false
    } finally { $key.Close() }
}

# ---------------------------------------------------------------- plan text

# $E keys: InstallDir, ProgramDataDir, AppDataDir, RepoRoot, SignalRgb ('Y'|'N'),
#   Found (Find-SignalRgbAutostart result), Lock (Test-OpenRgbLock result),
#   PawnIoInstaller (path or ''), FreeGb (number or $null), WhatIf ([bool])
function Get-SetupPlan {
    param([hashtable]$E)
    $c = $script:CanvasConst
    $L = New-Object System.Collections.Generic.List[string]
    $L.Add('canvas-rgb setup plan')
    $L.Add("  install dir : $($E.InstallDir)")
    $L.Add("  machine data: $($E.ProgramDataDir)")
    $L.Add("  user config : $($E.AppDataDir)")
    $L.Add('')
    $L.Add('Unelevated, before the UAC prompt:')
    if ($null -eq $E.FreeGb) {
        $L.Add("  1. check free space on C: (stop under $($c.MinFreeGb) GB)")
    } elseif ($E.FreeGb -lt $c.MinFreeGb) {
        $L.Add("  1. free space on C: is $($E.FreeGb) GB, under $($c.MinFreeGb) GB: would stop")
    } else {
        $L.Add("  1. free space on C: is $($E.FreeGb) GB, over $($c.MinFreeGb) GB: ok")
    }
    if ($E.Lock.Ok) {
        $L.Add("  2. OpenRGB lock ok: $($E.Lock.File) from $($E.Lock.Url); download, verify SHA-256, abort on mismatch, nothing extracted before the check passes")
    } else {
        $L.Add("  2. OpenRGB lock: would refuse (a real run exits non-zero here): $($E.Lock.Message)")
    }
    $L.Add('  3. build (planned only): tools/with-build-lock.ps1 cargo build --release -p canvas-daemon -p canvas-svc -p canvas-rgb-tray')
    $L.Add('  4. build (planned only): tools/with-build-lock.ps1 npm --prefix app/web run build  (runs first in a real run: the tray embeds app/web/out)')
    $sn = if ($E.Found.ServiceName) { $E.Found.ServiceName } else { $c.SignalRgbService }
    $L.Add("  5. SignalRGB answer: $($E.SignalRgb) (Y disables its autostart and the $sn service; N leaves SignalRGB as is)")
    if ($E.SignalRgb -eq 'Y') {
        $f = $E.Found
        $L.Add("       service $sn StartType now: $(if ($f.ServiceStartType) { $f.ServiceStartType } else { 'absent' })")
        foreach ($r in $f.RunValues) { $L.Add("       HKCU Run value to remove: $($r.name) = $($r.data)") }
        foreach ($s in $f.StartupFiles) { $L.Add("       Startup shortcut to move aside: $s") }
        if (@($f.RunValues).Count -eq 0 -and @($f.StartupFiles).Count -eq 0) { $L.Add('       no SignalRGB Run value or Startup shortcut found') }
    }
    $L.Add('')
    $L.Add('ONE UAC prompt: installer/setup-elevated.ps1 (Start-Process -Verb RunAs -Wait):')
    $L.Add("  6. create $($E.InstallDir); copy $($c.DaemonExe), $($c.TrayExe), $($c.ServiceExe), $($c.CliExe) from target\release")
    $L.Add("  7. write bin\canvas-rgb.cmd shim; extract verified OpenRGB zip to $($E.InstallDir)\openrgb")
    $L.Add("  8. $($E.ProgramDataDir): New-Item, then Set-Acl with SDDL $($c.MachineHomeSddl) before anything is written inside")
    $L.Add("     (STOP, never delete or take over, if the folder exists and is not owned by SYSTEM or Administrators)")
    if ($E.PawnIoInstaller) {
        $L.Add("  9. PawnIO: run the already-downloaded official installer $($E.PawnIoInstaller) (copied to a protected folder first; must be validly signed by the PawnIO publisher, CN=namazso.eu)")
    } else {
        $L.Add('  9. PawnIO: no -PawnIoInstaller given: skipped with a clear message (fans stay unavailable until PawnIO is installed)')
    }
    $L.Add("  10. sc.exe create $($c.ServiceName) start= auto; sc.exe failure reset= 86400 actions= restart/5000/restart/5000/restart/60000; sc.exe failureflag $($c.ServiceName) 1; start the service")
    if ($E.SignalRgb -eq 'Y') {
        $L.Add("  11. set $sn StartType Disabled; record the previous StartType in $($E.ProgramDataDir)\$($c.RestoreFile)")
    } else {
        $L.Add("  11. SignalRGB service left as is")
    }
    $L.Add("  11b. Installed apps entry $($c.UninstallKey) (name, version, publisher, icon, size; Uninstall runs $($E.InstallDir)\$($c.UninstallerDir)\uninstall.ps1); Start menu shortcut $($c.StartMenuShortcut)")
    $L.Add('')
    $L.Add('Unelevated, after the UAC child returns:')
    $L.Add("  12. create $($E.AppDataDir)\$($c.TokenFile) only if missing (64 lowercase hex from 32 random bytes, current user and SYSTEM; an existing file keeps its token and gets that ACL back)")
    $L.Add("  13. HKCU Run: $($c.RunKeyTray) = ""$($E.InstallDir)\$($c.TrayExe)""; delete any stale $($c.RunKeyDaemon) value (only the service starts the daemon)")
    if ($E.SignalRgb -eq 'Y') {
        $L.Add("  14. record SignalRGB's HKCU Run value and Startup shortcut in $($E.AppDataDir)\$($c.RestoreFile), then remove them")
    } else {
        $L.Add('  14. SignalRGB autostart left as is')
    }
    $L.Add("  15. add $($E.InstallDir)\bin to the user PATH")
    $L.Add("  16. start $($E.InstallDir)\$($c.TrayExe) as you, unelevated, with --after-update when canvas-rgb was already installed and --onboard on a fresh install (nothing under -WhatIf, or when setup.ps1 itself runs elevated)")
    return $L.ToArray()
}

# Whether setup.ps1 starts the tray after a successful run, and with which argument (#555). The
# developer install stops a running canvas-rgb in its elevated child, which ends the tray; the Inno
# installer starts it after its own run the same way, with --onboard or --after-update (#552).
# Returns:
#   'onboard'       - a fresh install: the tray opens on the onboarding (--onboard)
#   'after-update'  - canvas-rgb was already installed: the tray starts quietly (--after-update)
#   'skip-elevated' - setup.ps1 itself runs elevated, and the tray refuses to run elevated (#28):
#                     nothing is started, and the person is told to start it from the Start menu
#   'none'          - the plan mode (-WhatIf), or a run that did not succeed, starts nothing
# Pure: it reads nothing but these four facts.
function Get-SetupTrayDecision {
    param(
        [bool]$WasInstalled = $false,
        [bool]$ParentElevated = $false,
        [bool]$WhatIf = $false,
        [bool]$Succeeded = $true
    )
    if ($WhatIf -or -not $Succeeded) { return 'none' }
    if ($ParentElevated) { return 'skip-elevated' }
    if ($WasInstalled) { return 'after-update' }
    return 'onboard'
}

# ---------------------------------------------------------------- uninstall safety

# A trailing backslash inside a quoted command line escapes the closing quote under Windows
# argv rules and swallows the next switch, so the folder is quoted without one. One shared
# trim, used wherever $InstallDir is handed on: setup.ps1, uninstall.ps1 and the command below.
# Typed as "D:\canvas-rgb\" to setup.cmd the folder arrives here with that quote at its end, and
# with a switch after it the switch is inside the folder too: that one is refused.
function Trim-InstallDir {
    param([string]$Path)
    $trimmed = $Path.TrimEnd('\', '"')
    if ($trimmed.Contains('"')) {
        throw "STOP: -InstallDir '$trimmed' has a quote inside. Type the folder without a backslash at its end, such as `"$env:ProgramFiles\canvas-rgb`". Nothing was changed."
    }
    return $trimmed
}

# Uninstall deletes with -Recurse -Force, elevated, on a path the caller can choose. Like
# Assert-MachineHomeSafe on the setup side, this stops with a message and deletes nothing.
# A folder that exists must be an absolute, non-root, non-junction folder that holds a canvas-rgb
# program (so uninstall.ps1 -InstallDir C:\Users\me\Documents is refused). A missing folder passes:
# there is nothing to delete.
function Assert-InstallDirSafe {
    param([string]$Path)
    if ($Path -notmatch '^[A-Za-z]:\\') {
        throw "STOP: -InstallDir '$Path' is not an absolute drive path. Uninstall never guesses which folder to delete."
    }
    $full = Trim-InstallDir ([System.IO.Path]::GetFullPath($Path))
    if ($full -match '^[A-Za-z]:$') {
        throw "STOP: -InstallDir '$Path' is a drive root. Uninstall never deletes a whole drive."
    }
    if (-not (Test-Path -LiteralPath $full)) { return }
    $item = Get-Item -LiteralPath $full -Force
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
        throw ("STOP: '$full' is a junction or symbolic link. " +
               "Uninstall never follows or deletes it. Check it yourself and remove or fix it, then run uninstall again.")
    }
    $c = $script:CanvasConst
    $markers = @($c.DaemonExe, $c.ServiceExe, $c.TrayExe)
    $found = $markers | Where-Object { Test-Path -LiteralPath (Join-Path $full $_) -PathType Leaf }
    if (-not $found) {
        throw ("STOP: '$full' exists but holds none of $($markers -join ', '), so it is not a canvas-rgb install. " +
               "Nothing was changed. Pass the folder canvas-rgb was installed to.")
    }
}

# The per-user folders under %LOCALAPPDATA% that canvas-rgb creates: logs, tray state and diagnostics
# (%LOCALAPPDATA%\canvas-rgb), and the WebView2 editor profile (%LOCALAPPDATA%\com.chumby.canvas-rgb).
function Get-UserLocalDataDirs {
    param([string]$LocalAppData = $env:LOCALAPPDATA)
    if ([string]::IsNullOrWhiteSpace($LocalAppData)) { return @() }
    $c = $script:CanvasConst
    return @(
        (Join-Path $LocalAppData $c.AppName),
        (Join-Path $LocalAppData $c.AppIdentifier)
    )
}

# A per-user data folder deleted by -PurgeConfig. A junction or symbolic link in its place is
# refused before anything is uninstalled. One further up is refused by the delete itself.
function Assert-UserHomeSafe {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
        throw ("STOP: '$Path' is a junction or symbolic link. " +
               "Uninstall never follows or deletes it. Check it yourself and remove or fix it, then run uninstall again.")
    }
}

# What the service's crash-restore record says. canvas-rgb-svc writes bios-state.json BEFORE it takes
# a header off BIOS control and removes it once every header is back, so:
#   None    no file, or a file that lists no header: nothing can be under canvas-rgb control
#   Manual  at least one header is recorded as taken over (Headers names them)
#   Unknown the file exists and cannot be read as {"headers":{...}}: not proof of anything
function Get-BiosStateVerdict {
    param([string]$MachineHome)
    $path = Join-Path $MachineHome 'bios-state.json'
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { return [pscustomobject]@{ State = 'None'; Headers = @() } }
    try {
        $j = [System.IO.File]::ReadAllText($path) | ConvertFrom-Json
        if ($null -eq $j -or $null -eq $j.PSObject.Properties['headers']) { throw 'no headers property' }
        $names = @()
        if ($null -ne $j.headers) { $names = @($j.headers.PSObject.Properties | ForEach-Object { $_.Name }) }
        if ($names.Count -eq 0) { return [pscustomobject]@{ State = 'None'; Headers = @() } }
        return [pscustomobject]@{ State = 'Manual'; Headers = $names }
    } catch {
        return [pscustomobject]@{ State = 'Unknown'; Headers = @() }
    }
}

# canvas-rgb-svc --restore-bios exits non-zero when it cannot open any fan chip (no PawnIO driver and
# no NVIDIA GPU) or cannot write a header. Uninstall may go on only when nothing could be under
# canvas-rgb control. ok: it worked. skip: it failed but no header is recorded as manual.
# refuse: it failed and a header is (or may be) manual.
function Get-RestoreBiosDecision {
    param([int]$ExitCode, [string]$ManualState)
    if ($ExitCode -eq 0) { return 'ok' }
    if ($ManualState -eq 'None') { return 'skip' }
    return 'refuse'
}

# The command Settings > Installed apps runs. It names the folder canvas-rgb was installed to, so a
# custom -InstallDir uninstalls the right one.
function Get-UninstallCommand {
    param([string]$InstallDir, [string]$UninstallerDir)
    $InstallDir = Trim-InstallDir $InstallDir
    return 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $UninstallerDir 'uninstall.ps1') + '" -InstallDir "' + $InstallDir + '"'
}

# $E keys: InstallDir, ProgramDataDir, AppDataDir, PurgeConfig ([bool]),
#   ServiceExists ([bool]), MachineRestore, UserRestore (Read-RestoreFile results or $null)
function Get-UninstallPlan {
    param([hashtable]$E)
    $c = $script:CanvasConst
    $L = New-Object System.Collections.Generic.List[string]
    $L.Add('canvas-rgb uninstall plan')
    $L.Add("  install dir : $($E.InstallDir)")
    $L.Add("  machine data: $($E.ProgramDataDir)")
    $localDirs = @(if ($E.ContainsKey('LocalAppDataDirs') -and $E.LocalAppDataDirs) { $E.LocalAppDataDirs })
    $userState = if ($E.PurgeConfig) { 'deleted: -PurgeConfig' } else { 'kept' }
    $L.Add("  user config : $($E.AppDataDir)  ($userState)")
    foreach ($d in $localDirs) {
        $L.Add("  user data   : $d  ($userState)")
    }
    $L.Add('')
    $L.Add('ONE UAC prompt: installer/uninstall-elevated.ps1 (Start-Process -Verb RunAs -Wait):')
    $L.Add("  0. check first, change nothing: $($E.InstallDir) is a canvas-rgb install (not a drive root, junction or other folder); $($E.ProgramDataDir) is not a junction and is owned by SYSTEM or Administrators")
    $L.Add("  1. stop service $($c.ServiceName)$(if ($E.ServiceExists) { '' } else { ' (not installed: skipped)' }): its shutdown hands the fan headers it drives back to BIOS, and a running service would take a header back to manual within a second; stop here if it will not stop")
    $L.Add("  2. THEN: $($E.InstallDir)\$($c.ServiceExe) --restore-bios (the fan headers it drove to BIOS, before anything is deleted); report its exit code; stop if it fails while $($E.ProgramDataDir)\bios-state.json records a manual header (a PC with no fan driver has none: carry on)")
    $L.Add("  3. delete service $($c.ServiceName)")
    $L.Add("  4. remove the Installed apps entry and the Start menu shortcut, then $($E.InstallDir)")
    if ($E.MachineRestore -and $E.MachineRestore.service) {
        $L.Add("  5. restore $($E.MachineRestore.service.name) StartType to $($E.MachineRestore.service.startType) (from $($E.ProgramDataDir)\$($c.RestoreFile))")
    } elseif ($E.MachineRestoreError) {
        $L.Add("  5. restore record unreadable: $($E.MachineRestoreError). The SignalRGB service will NOT be restored; the record is kept")
    } else {
        $L.Add("  5. no machine SignalRGB restore record: the SignalRGB service is left as is")
    }
    $L.Add($(if ($E.PurgeConfig) { "  6. delete $($E.ProgramDataDir) (-PurgeConfig)" } else { "  6. keep $($E.ProgramDataDir) (fans.toml and logs); only $($c.RestoreFile) is deleted after use" }))
    $L.Add('')
    $L.Add('Unelevated, after the UAC child returns:')
    $L.Add("  7. remove HKCU Run values $($c.RunKeyDaemon) and $($c.RunKeyTray)")
    if ($E.UserRestore) {
        foreach ($r in @($E.UserRestore.runValues)) { $L.Add("  8. restore HKCU Run value $($r.name) = $($r.data)") }
        foreach ($s in @($E.UserRestore.startupShortcuts)) { $L.Add("  8. restore Startup shortcut $($s.originalPath)") }
    } elseif ($E.UserRestoreError) {
        $L.Add("  8. restore record unreadable: $($E.UserRestoreError). SignalRGB's start-up setting will NOT be restored; the record is kept and this uninstall will exit non-zero")
    } else {
        $L.Add('  8. no user SignalRGB restore record: SignalRGB autostart left as is')
    }
    $L.Add("  9. remove $($E.InstallDir)\bin from the user PATH")
    $purgeTargets = (@($E.AppDataDir) + $localDirs) -join ', '
    $L.Add($(if ($E.PurgeConfig) { "  10. delete $purgeTargets (-PurgeConfig)" } else { "  10. keep $purgeTargets" }))
    return $L.ToArray()
}

# ---------------------------------------------------------------- payload and Inno mode

# Where the four binaries come from. A prebuilt payload directory (the Inno installer) wins; otherwise the
# repo build output. Pure: no disk access.
function Resolve-PayloadSource {
    param([string]$PayloadDir = '', [string]$RepoRoot = '')
    if ($PayloadDir) { return $PayloadDir }
    if ($RepoRoot) { return (Join-Path $RepoRoot 'target\release') }
    throw 'Give -PayloadDir (a prebuilt payload) or -RepoRoot (a source checkout).'
}

# One row per binary: From, To, Copy. Copy is $false when the source already is the destination (the Inno
# installer put the files in the install dir itself). Pure: no disk access.
function Get-PayloadCopyPlan {
    param([string]$SourceDir, [string]$InstallDir)
    $c = $script:CanvasConst
    $same = ([System.IO.Path]::GetFullPath($SourceDir).TrimEnd('\') -ieq [System.IO.Path]::GetFullPath($InstallDir).TrimEnd('\'))
    foreach ($exe in $c.DaemonExe, $c.TrayExe, $c.ServiceExe, $c.CliExe) {
        [pscustomobject]@{ Exe = $exe; From = (Join-Path $SourceDir $exe); To = (Join-Path $InstallDir $exe); Copy = (-not $same) }
    }
}

# Which machine-wide extras the elevated install writes. The script install owns the Installed apps entry and
# the Start menu shortcut; the Inno installer owns both (its own uninstall key and [Icons]), and the script
# removes the older script-made key so Settings shows ONE entry.
function Get-InstallEntryDecision {
    param([bool]$InnoMode)
    [pscustomobject]@{
        WriteUninstallEntry = -not $InnoMode
        CopyUninstaller     = -not $InnoMode
        WriteStartMenu      = -not $InnoMode
        RemoveLegacyEntry   = $InnoMode
    }
}

# What uninstall-elevated removes itself. In Inno mode the Inno uninstaller is the running exe inside the
# install dir and removes the files, its own key and the shortcut afterwards; the script then only stops
# and deregisters what Inno knows nothing about. The Inno key is removed in script mode too, so a script
# uninstall of an Inno-made install leaves no stale entry.
function Get-UninstallRemovalDecision {
    param([bool]$InnoMode)
    [pscustomobject]@{
        RemoveInstallDir  = -not $InnoMode
        RemoveScriptEntry = -not $InnoMode
        RemoveInnoEntry   = -not $InnoMode
        RemoveShortcut    = -not $InnoMode
    }
}

# Is $Path inside $Dir? Both are compared as full paths, case-insensitively, without the trailing
# separator. The folder itself is not "inside" itself. Pure: no disk access.
function Test-PathUnder {
    param([string]$Path, [string]$Dir)
    if ([string]::IsNullOrWhiteSpace($Path) -or [string]::IsNullOrWhiteSpace($Dir)) { return $false }
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
    $root = [System.IO.Path]::GetFullPath($Dir).TrimEnd('\')
    if ($full -ieq $root) { return $false }
    return $full.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)
}

# Is $Path inside the OpenRGB tree <install>\openrgb, or inside a leftover sibling of it
# (<install>\openrgb.old, openrgb.new, ...)? An OpenRGB that runs from a sibling holds files just
# as the live one does. Pure: no disk access.
function Test-PathInOpenRgbTree {
    param([string]$Path, [string]$OpenRgbDir)
    if ([string]::IsNullOrWhiteSpace($Path) -or [string]::IsNullOrWhiteSpace($OpenRgbDir)) { return $false }
    $root = [System.IO.Path]::GetFullPath($OpenRgbDir).TrimEnd('\')
    $parent = [System.IO.Path]::GetDirectoryName($root)
    $leaf = [System.IO.Path]::GetFileName($root)
    if (-not $parent -or -not $leaf) { return $false }
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
    if (-not $full.StartsWith($parent.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) { return $false }
    $rel = $full.Substring($parent.TrimEnd('\').Length + 1)
    $parts = $rel.Split('\')
    if ($parts.Count -lt 2) { return $false }
    return ($parts[0] -ieq $leaf) -or ($parts[0] -like ($leaf + '.*'))
}

# What to do about each OpenRGB process before the install folder is touched. Pure given the
# list: each entry is @{ Id; Path }, and Path is '' when the path could not be read.
#   Stop       - it runs from <install>\openrgb or a leftover openrgb.* beside it: stop it.
#   Unreadable - its path could not be read: Setup cannot tell whether it holds the folder, so
#                the update must stop there (a refusal), never carry on past it.
#   neither    - it runs from somewhere else (the owner's own OpenRGB): left alone.
function Get-OpenRgbStopPlan {
    param([string]$OpenRgbDir, [object[]]$Processes = @())
    $plan = @()
    foreach ($p in $Processes) {
        $path = [string]$p.Path
        if ([string]::IsNullOrWhiteSpace($path)) {
            $plan += [pscustomobject]@{ Id = [int]$p.Id; Path = ''; Stop = $false; Unreadable = $true; Why = 'its path could not be read, so it could be holding the folder' }
        } elseif (Test-PathInOpenRgbTree -Path $path -OpenRgbDir $OpenRgbDir) {
            $plan += [pscustomobject]@{ Id = [int]$p.Id; Path = $path; Stop = $true; Unreadable = $false; Why = 'it runs from the install folder' }
        } else {
            $plan += [pscustomobject]@{ Id = [int]$p.Id; Path = $path; Stop = $false; Unreadable = $false; Why = 'it runs from somewhere else' }
        }
    }
    return $plan
}

# The OpenRGB processes on this PC, with the path each one runs from. The path of a process that
# runs as another user (the service starts OpenRGB as SYSTEM) can only be read elevated, so this
# belongs to the elevated steps. A path that cannot be read is ''. If the process list itself
# cannot be read, that is a refusal: an empty list would read as "nothing is running" (#60).
# -State says what state the PC is in when the refusal comes too late for "Nothing was changed";
# -Retry says what to run again (setup or the uninstall).
function Get-OpenRgbProcessList {
    param([string]$State = '', [string]$Retry = 'run setup again')
    $out = @()
    try {
        $found = @(Get-CimInstance Win32_Process -Filter "Name='OpenRGB.exe'" -ErrorAction Stop)
    } catch {
        $was = if ($State) { $State } else { 'Nothing was changed.' }
        throw ("Setup could not list the programs that are running ($($_.Exception.Message)), so it cannot tell whether OpenRGB is. " +
               "$was Close OpenRGB (or restart the PC) and $Retry.")
    }
    foreach ($w in $found) {
        $path = [string]$w.ExecutablePath
        if ([string]::IsNullOrWhiteSpace($path)) {
            # WMI leaves the path of a process that runs as another user empty. The image module of
            # the process names it, and so does the process object itself.
            try {
                $p = Get-Process -Id $w.ProcessId -ErrorAction SilentlyContinue
                if ($p) {
                    if ($p.Path) { $path = [string]$p.Path }
                    elseif ($p.Modules -and $p.Modules.Count -gt 0) { $path = [string]$p.Modules[0].FileName }
                }
            } catch { $path = '' }
        }
        $out += [pscustomobject]@{ Id = [int]$w.ProcessId; Path = $path }
    }
    return $out
}

# The OpenRGB tree of an install and the leftovers beside it: the <install>\openrgb folder and
# every <install>\openrgb.* folder. These are the folders an OpenRGB can run from and hold files
# in, so they are the folders an update must replace and an uninstall must not delete half way.
# The ones that exist, in a stable order.
function Get-OpenRgbTreeFolders {
    param([string]$InstallDir)
    $out = @()
    if ([string]::IsNullOrWhiteSpace($InstallDir)) { return $out }
    if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) { return $out }
    foreach ($d in @(Get-ChildItem -LiteralPath $InstallDir -Directory -ErrorAction SilentlyContinue | Sort-Object Name)) {
        if ($d.Name -ieq 'openrgb' -or $d.Name -like 'openrgb.*') { $out += $d.FullName }
    }
    return $out
}

# The plain sentence for an OpenRGB that stops the update. Names the pid and says what to do.
# -State says what state the PC is in when the refusal comes too late for "Nothing was changed"
# to be true: something was stopped, or the new files are already in place. Without it the
# sentence says nothing was changed, which is only true when the refusal came first.
function Get-OpenRgbRefusal {
    param([object[]]$Rows, [string]$What, [string]$State = '')
    $ids = (@($Rows | ForEach-Object { $_.Id }) -join ', ')
    $word = if (@($Rows).Count -gt 1) { 'pids' } else { 'pid' }
    if ($State) {
        return "OpenRGB ($word $ids) $What. $State Close OpenRGB, or restart the PC, and run setup again."
    }
    return "OpenRGB ($word $ids) $What. Close OpenRGB, or restart the PC, and run setup again. Nothing was changed."
}

# The OpenRGB processes that stop the update before anything is touched: every one whose path
# cannot be read. Setup cannot tell whether it holds files it must replace, so it refuses here,
# while nothing has been stopped or deleted yet (#60).
function Get-OpenRgbBlockers {
    param([string]$InstallDir, [string]$State = '')
    if ([string]::IsNullOrWhiteSpace($InstallDir)) { return @() }
    $dir = Join-Path $InstallDir 'openrgb'
    $plan = @(Get-OpenRgbStopPlan -OpenRgbDir $dir -Processes @(Get-OpenRgbProcessList -State $State))
    return @($plan | Where-Object { $_.Unreadable })
}

# The OpenRGB folders of an install that must be KEPT because an OpenRGB in them is still
# running. The uninstall deletes the other folders and keeps these whole: a folder that holds a
# running OpenRGB must not be deleted half way (#60).
# -Stop is what Stop-BundledOpenRgb returned.
function Get-OpenRgbFoldersToKeep {
    param([string]$InstallDir, $Stop)
    $keep = @()
    if (-not $Stop) { return $keep }
    foreach ($t in @(Get-OpenRgbTreeFolders -InstallDir $InstallDir)) {
        # An OpenRGB whose path could not be read may be in any of them: keep them all.
        $holds = ($Stop.Unreadable.Count -gt 0)
        if (-not $holds) {
            foreach ($row in @($Stop.Stuck)) {
                if (Test-PathUnder -Path $row.Path -Dir $t) { $holds = $true; break }
            }
        }
        if ($holds) { $keep += $t }
    }
    return $keep
}

# Stops every OpenRGB that runs from <InstallDir>\openrgb or from a leftover openrgb.* beside it,
# so nothing holds a file in the folder that is about to be replaced (#60). One log line per
# process stopped. An OpenRGB that runs from somewhere else is left alone.
# It never throws: what happened is returned, and the caller decides. The update refuses; the
# uninstall keeps the folder whole instead of deleting it half way.
#   @{ Lines = the log lines; Stopped; Stuck; Unreadable }
function Stop-BundledOpenRgb {
    param([string]$InstallDir, [string]$State = '', [string]$Retry = 'run setup again')
    $out = @()
    $stopped = @()
    $stuck = @()
    $unreadable = @()
    if (-not [string]::IsNullOrWhiteSpace($InstallDir)) {
        $dir = Join-Path $InstallDir 'openrgb'
        $plan = @(Get-OpenRgbStopPlan -OpenRgbDir $dir -Processes @(Get-OpenRgbProcessList -State $State -Retry $Retry))
        # An OpenRGB whose path cannot be read is not stopped: it may be the owner's own.
        $unreadable = @($plan | Where-Object { $_.Unreadable })
        foreach ($row in $unreadable) { $out += "  an OpenRGB (pid $($row.Id)) could not be placed: its path could not be read; it is left running" }
        foreach ($row in @($plan | Where-Object { $_.Stop })) {
            Stop-Process -Id $row.Id -Force -ErrorAction SilentlyContinue
            $gone = $false
            for ($i = 0; $i -lt 50; $i++) {
                if (-not (Get-Process -Id $row.Id -ErrorAction SilentlyContinue)) { $gone = $true; break }
                Start-Sleep -Milliseconds 100
            }
            if ($gone) { $out += "  stopped the bundled OpenRGB (pid $($row.Id)) at $($row.Path)"; $stopped += $row }
            else { $stuck += $row; $out += "  the bundled OpenRGB (pid $($row.Id)) at $($row.Path) did not stop" }
        }
    }
    return [pscustomobject]@{ Lines = $out; Stopped = $stopped; Stuck = $stuck; Unreadable = $unreadable }
}

# The last check before the folder is touched: no OpenRGB may still run from the tree or from a
# leftover sibling, and none may have a path nobody can read. Throws the plain refusal if one does.
# -State says what is already true (the new files are in place), so the message does not claim
# that nothing was changed when something was.
function Assert-NoOpenRgbRunning {
    param([string]$InstallDir, [string]$State = '')
    $dir = Join-Path $InstallDir 'openrgb'
    $plan = @(Get-OpenRgbStopPlan -OpenRgbDir $dir -Processes @(Get-OpenRgbProcessList -State $State))
    $blind = @($plan | Where-Object { $_.Unreadable })
    if ($blind.Count -gt 0) { throw (Get-OpenRgbRefusal -Rows $blind -What 'is running and Setup cannot tell where it runs from, so it cannot tell whether it holds files that Setup must replace' -State $State) }
    $held = @($plan | Where-Object { $_.Stop })
    if ($held.Count -gt 0) { throw (Get-OpenRgbRefusal -Rows $held -What ("is still running from '" + $held[0].Path + "'") -State $State) }
}

# True when the folder holds the two files without which it is not OpenRGB.
function Test-OpenRgbTreeWhole {
    param([string]$Dir)
    foreach ($must in 'OpenRGB.exe', 'platforms\qwindows.dll') {
        if (-not (Test-Path -LiteralPath (Join-Path $Dir $must) -PathType Leaf)) { return $false }
    }
    return $true
}

# One folder rename. A function of its own so a test can make a rename fail.
function Move-OpenRgbDir {
    param([string]$From, [string]$To)
    [System.IO.Directory]::Move($From, $To)
}

# Puts the verified OpenRGB zip in place, whole. The live folder is never deleted in place: the
# zip is unpacked into a sibling folder, checked, and swapped in (#60).
# At every point either <install>\openrgb is whole, or a whole tree exists that the next run
# puts back first:
#   1. no OpenRGB may still run from the tree or a leftover sibling (else: refuse, nothing changed);
#   2. a crash between the two renames leaves openrgb missing and the old tree whole in
#      openrgb.old: that tree is restored before anything else;
#   3. the zip is unpacked beside, and checked, before any old tree is deleted;
#   4. only then is a leftover openrgb.old removed, the live folder renamed to openrgb.old, the
#      new one renamed into place, and openrgb.old deleted last.
# -State says what is already true when the caller's install has copied the new program files:
# the message must not claim that nothing was changed when the files are already in place.
# Returns @{ Path = the live folder; Notes = the lines worth logging }.
function Install-OpenRgbTree {
    param([string]$Zip, [string]$InstallDir, [string]$State = '')
    $notes = @()
    if ([string]::IsNullOrWhiteSpace($InstallDir)) { throw 'Install-OpenRgbTree needs the install folder.' }
    if (-not (Test-Path -LiteralPath $Zip -PathType Leaf)) { throw "the OpenRGB zip is not there: $Zip" }
    # What a refusal may say about the install folder. Without a state from the caller nothing has
    # been copied yet, so "Nothing was changed." is true.
    $note = if ($State) { "$State." } else { 'Nothing was changed.' }
    $live = Join-Path $InstallDir 'openrgb'
    $staged = Join-Path $InstallDir 'openrgb.new'
    $retired = Join-Path $InstallDir 'openrgb.old'

    # 1. Nothing runs from the tree: a running OpenRGB keeps its folder renameable but not
    #    deletable, which is how a half-deleted tree was left behind.
    Assert-NoOpenRgbRunning -InstallDir $InstallDir -State $State

    # 2. An interrupted earlier update: the old tree is whole in openrgb.old and openrgb is gone.
    if (-not (Test-Path -LiteralPath $live) -and (Test-Path -LiteralPath $retired) -and (Test-OpenRgbTreeWhole -Dir $retired)) {
        try { Move-OpenRgbDir -From $retired -To $live } catch {
            throw "an earlier update was interrupted and the OpenRGB folder could not be put back from '$retired' ($($_.Exception.Message)). $note Run setup again."
        }
        $notes += '  an earlier update was interrupted: the OpenRGB folder was put back first'
    }

    # 3. Unpack beside the live folder, never into it. A staged folder from an earlier attempt is
    #    never whole-and-needed (the old tree is in openrgb or openrgb.old), so it is cleared.
    if (Test-Path -LiteralPath $staged) {
        try { Remove-UserTreeNoFollow -Root $staged | Out-Null } catch { throw "the folder '$staged' from an earlier attempt could not be removed ($($_.Exception.Message)). Remove it by hand and run setup again. $note" }
    }
    New-Item -ItemType Directory -Path $staged -Force | Out-Null
    try {
        Expand-Archive -LiteralPath $Zip -DestinationPath $staged -Force
        $kids = @(Get-ChildItem -LiteralPath $staged)
        if ($kids.Count -eq 1 -and $kids[0].PSIsContainer) {
            # The zip has one top-level folder: lift its contents so openrgb\OpenRGB.exe exists.
            $inner = $kids[0].FullName
            Get-ChildItem -LiteralPath $inner | Move-Item -Destination $staged -Force
            Remove-Item -LiteralPath $inner -Force
        }
        foreach ($must in 'OpenRGB.exe', 'platforms\qwindows.dll') {
            if (-not (Test-Path -LiteralPath (Join-Path $staged $must) -PathType Leaf)) {
                throw "the OpenRGB folder is not complete: $must is missing from the extracted tree"
            }
        }
    } catch {
        # The live folder was never touched: clear what was unpacked and say what went wrong.
        try { Remove-UserTreeNoFollow -Root $staged | Out-Null } catch { }
        throw
    }

    # 4. The new tree is whole and checked, so an old leftover is no longer the only copy.
    if (Test-Path -LiteralPath $retired) {
        try { Remove-UserTreeNoFollow -Root $retired | Out-Null } catch {
            try { Remove-UserTreeNoFollow -Root $staged | Out-Null } catch { }
            throw ("the folder '$retired' from an earlier update could not be removed ($($_.Exception.Message)). " +
                   "Close OpenRGB (or whatever else is using it) and run setup again. $note")
        }
    }
    $hadLive = Test-Path -LiteralPath $live
    if ($hadLive) {
        try {
            Move-OpenRgbDir -From $live -To $retired
        } catch {
            try { Remove-UserTreeNoFollow -Root $staged | Out-Null } catch { }
            throw ("the OpenRGB folder '$live' could not be moved aside ($($_.Exception.Message)). " +
                   "Close OpenRGB and run setup again. The folder was left as it was.")
        }
    }
    try {
        Move-OpenRgbDir -From $staged -To $live
    } catch {
        $why = $_.Exception.Message
        $putBack = $true
        if ($hadLive) { try { Move-OpenRgbDir -From $retired -To $live } catch { $putBack = $false; $backWhy = $_.Exception.Message } }
        if ($putBack) { try { Remove-UserTreeNoFollow -Root $staged | Out-Null } catch { } }
        if (-not $hadLive) {
            throw "the new OpenRGB folder could not be put in place ($why). There was no OpenRGB folder before."
        } elseif ($putBack) {
            throw "the new OpenRGB folder could not be put in place ($why). The old folder was put back."
        } else {
            throw ("the new OpenRGB folder could not be put in place ($why), and the old folder could not be put back either ($backWhy). " +
                   "The old OpenRGB is whole in '$retired'; run setup again and it is put back first.")
        }
    }

    # The old tree goes away last. A file a running OpenRGB still holds only leaves it behind: the
    # live tree is whole either way.
    if ($hadLive) {
        try {
            Remove-UserTreeNoFollow -Root $retired | Out-Null
        } catch {
            $notes += "  the old OpenRGB folder could not be removed ($($_.Exception.Message)); it stays at $retired and goes on the next run"
        }
    }
    return [pscustomobject]@{ Path = $live; Notes = $notes }
}

# The service. Its shutdown hands the fans back to BIOS, so it has to be stopped before anything
# in the install folder is replaced. Split out of Stop-CanvasRgbRunning so a test can stand in for
# it: it touches the real service.
# Returns @{ Lines; WasRunning }.
function Stop-CanvasRgbService {
    $c = $script:CanvasConst
    $out = @()
    $svc = Get-Service -Name $c.ServiceName -ErrorAction SilentlyContinue
    $running = [bool]($svc -and $svc.Status -ne 'Stopped')
    if ($running) {
        Stop-Service -Name $c.ServiceName -Force
        $svc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
        $out += "  stopped existing service $($c.ServiceName)"
    }
    return [pscustomobject]@{ Lines = $out; WasRunning = $running }
}

# The daemon, the tray and the CLI: they hold the binaries open. Split out so a test can stand in
# for it: it touches the real processes.
function Stop-CanvasRgbUserProcesses {
    $out = @()
    foreach ($n in 'canvas-rgbd', 'canvas-rgb', 'canvas-rgb-cli') {
        Get-Process -Name $n -ErrorAction SilentlyContinue | ForEach-Object { $_ | Stop-Process -Force; $out += "  stopped running $n" }
    }
    return $out
}

# Starts the service again when an update stopped it and then could not carry on. The install
# folder holds a whole set of files, so this is safe; a service that will not start is said so.
# -WasRunning is what Stop-CanvasRgbService reported: only a service this run stopped is started
# again. A service the user had stopped on purpose stays stopped.
# -Result says what happened: Started is true when the service runs now, Failed when it could
# not be started, Missing when there is no such service at all (nothing to start). The caller
# needs that to tell the truth about the state of the PC (#65).
function Start-CanvasRgbService {
    param([bool]$WasRunning = $false, [hashtable]$Result = @{})
    $c = $script:CanvasConst
    $out = @()
    $Result.Started = $false
    $Result.Failed = $false
    $Result.Missing = $false
    if (-not $WasRunning) { return $out }
    $svc = Get-Service -Name $c.ServiceName -ErrorAction SilentlyContinue
    if (-not $svc) {
        $Result.Missing = $true
        $out += "  the service $($c.ServiceName) is not installed, so it could not be started again"
        return $out
    }
    if ($svc.Status -eq 'Running') { $Result.Started = $true; return $out }
    try {
        Start-Service -Name $c.ServiceName
        (Get-Service -Name $c.ServiceName).WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
        $Result.Started = $true
        $out += "  started the service $($c.ServiceName) again"
    } catch {
        $Result.Failed = $true
        $out += "  the service $($c.ServiceName) could not be started again ($($_.Exception.Message))"
    }
    return $out
}

# Whether the service may be started again after an install that did not finish (#65, #950).
#   StoppedRunningService: this run stopped a running service (the first step did).
#   ElevatedStepRan: the machine-wide step ran; it starts the service itself when it fails, so
#     starting it again here would be a second start.
#   CopyStarted: Inno's copy of the files started. Until the machine-wide step has run, the install
#     folder may hold a mix of the old and the new files: the service must not be started from that.
#   ServiceUpdate: the service ran this setup, so it was running. Its start is what finishes the
#     update (the tray, the message), so it is asked for whenever the files allow it, even after
#     the machine-wide step: a service that already runs is not started twice.
# Returns:
#   'restart'         - start the service again
#   'not-stopped'     - this run stopped no running service: there is nothing to start
#   'already-handled' - the machine-wide step starts the service itself
#   'leave-stopped'   - a mix of files: the service stays stopped, also after a restart of the PC
#                        (the fans are then on the motherboard's own curve, which is safe)
# Pure: it looks at nothing but these four facts.
function Get-InstallRestartDecision {
    param([bool]$StoppedRunningService = $false, [bool]$ElevatedStepRan = $false, [bool]$CopyStarted = $false, [bool]$ServiceUpdate = $false)
    if ($CopyStarted -and -not $ElevatedStepRan) { return 'leave-stopped' }
    if ($ServiceUpdate) { return 'restart' }
    if (-not $StoppedRunningService) { return 'not-stopped' }
    if ($ElevatedStepRan) { return 'already-handled' }
    return 'restart'
}

# The record that canvas-rgb's setup, not the person, set the service to Manual. In the machine
# home, beside the other records setup keeps.
function Get-ServiceHoldMarkerPath {
    $c = Get-CanvasConst
    return (Join-Path (Join-Path $env:ProgramData $c.AppName) 'service-hold.marker')
}

function Clear-ServiceHoldMarker {
    $path = Get-ServiceHoldMarkerPath
    try { if (Test-Path -LiteralPath $path -PathType Leaf) { Remove-Item -LiteralPath $path -Force } } catch { }
}

# The second way to set Manual, when Set-Service refuses. Split out so a test can stand in for it.
# The absolute path: a bare name resolves through PATH, which a user may control.
function Invoke-ServiceDemandStart {
    param([string]$Name)
    & (Join-Path $env:SystemRoot 'System32\sc.exe') config $Name start= demand | Out-Null
    return ($LASTEXITCODE -eq 0)
}

# Keeps a service whose files are, or are about to be, a mix from starting with Windows (Manual),
# or gives that back (Automatic) once the folder holds a whole set again (#950). A hold is recorded,
# and only a recorded one is released: a Manual the person set themselves stays. No service, or one
# the user disabled: nothing to do. -Result.Failed: the service still starts with Windows.
function Set-CanvasRgbServiceHold {
    param([bool]$Hold, [hashtable]$Result = @{})
    $c = $script:CanvasConst
    $Result.Failed = $false
    $svc = Get-Service -Name $c.ServiceName -ErrorAction SilentlyContinue
    if (-not $svc) { return }
    $marker = Get-ServiceHoldMarkerPath
    if (-not $Hold) {
        if (-not (Test-Path -LiteralPath $marker -PathType Leaf)) { return }
        if ([string]$svc.StartType -eq 'Manual') {
            try { Set-Service -Name $c.ServiceName -StartupType Automatic }
            catch { "  could not set $($c.ServiceName) to Automatic start ($($_.Exception.Message))"; return }
            "  $($c.ServiceName) start type is now Automatic"
        }
        Clear-ServiceHoldMarker
        return
    }
    if ([string]$svc.StartType -ne 'Automatic') { return }
    # Recorded first: a setup killed between the two leaves a record with nothing to release.
    try {
        Assert-MachineHomeSafe -Path (Split-Path -Parent $marker)
        [System.IO.File]::WriteAllText($marker, "held`r`n")
    } catch { "  could not record that setup holds $($c.ServiceName) ($($_.Exception.Message))" }
    try {
        Set-Service -Name $c.ServiceName -StartupType Manual
    } catch {
        "  could not set $($c.ServiceName) to Manual start ($($_.Exception.Message)); trying sc.exe"
        if (-not (Invoke-ServiceDemandStart -Name $c.ServiceName)) {
            $Result.Failed = $true
            "  sc.exe could not either: Windows may still start it at the next restart"
            return
        }
    }
    "  $($c.ServiceName) start type is now Manual"
}

# The words that refuse a setup run by hand while an earlier update's setup still runs, or ''. The
# service's marker names that setup (PID and creation time) and what of it could not be ended (#950).
# Two setups would write the install folder at once. A marker that is missing or cannot be read
# blocks nothing; a process whose creation time cannot be told counts as the recorded one.
function Get-RunningUpdateRefusal {
    param([string]$Path = '')
    if (-not $Path) {
        $c = Get-CanvasConst
        $Path = Join-Path (Join-Path $env:ProgramData $c.AppName) 'updates\update-pending.json'
    }
    $recorded = New-Object System.Collections.ArrayList
    try {
        if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '' }
        $m = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
        [void]$recorded.Add(@([int]$m.setup_pid, [int64]$m.setup_created))
        foreach ($s in @($m.survivors)) { if ($s) { [void]$recorded.Add(@([int]$s[0], [int64]$s[1])) } }
    } catch { return '' }
    foreach ($r in $recorded) {
        if (-not $r[0]) { continue }
        $p = Get-Process -Id $r[0] -ErrorAction SilentlyContinue
        if (-not $p) { continue }
        $born = 0
        try { $born = $p.StartTime.ToFileTimeUtc() } catch { }
        if (-not $r[1] -or -not $born -or $born -eq $r[1]) {
            return 'An earlier update is still running. Wait for it to finish, or restart your PC, then run setup again.'
        }
    }
    return ''
}

# Runs the service exe to hand every fan header back to BIOS. Split out so a test can stand in for
# it: it runs a program as SYSTEM, which a test must never do. Returns the exit code.
function Invoke-RestoreBios {
    param([string]$Exe)
    & $Exe --restore-bios | Out-Host
    return $LASTEXITCODE
}

# Deletes the service (it is stopped already). Split out so a test can stand in for it: it runs
# sc.exe, which a test must never do. Returns what sc.exe said and its exit code.
function Remove-CanvasRgbService {
    param([string]$ServiceName)
    $sc = Join-Path $env:SystemRoot 'System32\sc.exe'   # absolute: a bare name resolves through PATH, which a user may control
    $out = @()
    & $sc delete $ServiceName | ForEach-Object { $out += "$_" }
    return [pscustomobject]@{ Lines = $out; ExitCode = $LASTEXITCODE }
}

# Deletes a folder and everything in it, and says when the delete stopped half way. A recursive
# delete that throws (a file is in use) has already removed what came before it, so "it threw"
# does not mean "nothing went". The items under the path are counted before and after: when the
# delete throws and the count fell, $Result.Partial is true. The error is thrown again (#64).
function Remove-TreeCounting {
    param([string]$Path, [hashtable]$Result)
    $ErrorActionPreference = 'Stop'
    $Result.Partial = $false
    $before = Measure-TreeItems -Path $Path
    try {
        Remove-Item -LiteralPath $Path -Recurse -Force
    } catch {
        $Result.Partial = ((Measure-TreeItems -Path $Path) -lt $before)
        throw
    }
}

# The number of items in a folder, the folder itself included; 0 when it is gone.
function Measure-TreeItems {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return 0 }
    return 1 + @(Get-ChildItem -LiteralPath $Path -Recurse -Force -ErrorAction SilentlyContinue).Count
}

# ---- the hand-off between the two Inno steps (#60) ----
# The Inno installer stops canvas-rgb before it copies anything (stop-canvas.ps1, PrepareToInstall)
# and runs the elevated step after it copied the files (setup-elevated.ps1). The second step finds
# the service already stopped, so it cannot know that this run stopped it: without this marker a
# failure there leaves canvas-rgb down and every fan back on the motherboard's own settings.
# The marker is one file in the protected machine home, so only an administrator can write it, and
# it says one thing: this run stopped a running service.
function Get-StoppedServiceMarkerPath {
    $c = Get-CanvasConst
    return (Join-Path (Join-Path $env:ProgramData $c.AppName) 'stopped-service.marker')
}

# Records that this run stopped a running service. Nothing is written when the service was already
# stopped (the user may have stopped it on purpose): that one must not be started again.
# The machine home is never created here: without one there was no installation, so nothing was
# stopped and there is nothing to record.
# The machine home is written like every other machine-home write: the check comes first, and a
# folder that is not safe is never written to (#65). The check stops with its own message (it
# throws), so the reason ends up in the log instead of being swallowed.
function Set-StoppedServiceMarker {
    param([string]$Path = '')
    if (-not $Path) { $Path = Get-StoppedServiceMarkerPath }
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $dir -PathType Container)) { return $false }
    Assert-MachineHomeSafe -Path $dir
    try {
        [System.IO.File]::WriteAllText($Path, "stoppedByThisRun=yes`r`nservice=$($script:CanvasConst.ServiceName)`r`n")
        return $true
    } catch { return $false }
}

# True when the marker says this run stopped a running service.
function Test-StoppedServiceMarker {
    param([string]$Path = '')
    if (-not $Path) { $Path = Get-StoppedServiceMarkerPath }
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    try { $text = [System.IO.File]::ReadAllText($Path) } catch { return $false }
    return ($text -match 'stoppedByThisRun=yes')
}

# Removes the marker: it is about one run only.
function Clear-StoppedServiceMarker {
    param([string]$Path = '')
    if (-not $Path) { $Path = Get-StoppedServiceMarkerPath }
    try { if (Test-Path -LiteralPath $Path -PathType Leaf) { Remove-Item -LiteralPath $Path -Force } } catch { }
}

# ---- a restart that stop-canvas.ps1 tried and could not finish (#77) ----
# When the stop step fails it starts the service again itself. A start that fails is otherwise known
# only from the log. This marker carries the plain sentence Inno shows in Setup's final note; it is
# written only when the restart really failed, so a later success cannot show a false note. Like the
# stopped-service marker it lives in the protected machine home, which is never created here.
$script:RestartFailedWords = 'canvas-rgb could not be started again after setup failed. Run setup again; until then your fans are on your motherboard''s own settings.'

function Get-RestartFailedMarkerPath {
    $c = Get-CanvasConst
    return (Join-Path (Join-Path $env:ProgramData $c.AppName) 'restart-failed.marker')
}

# Best effort: this runs inside the failure handler, and a home that is missing or unsafe must not
# turn the failure into a different one.
function Set-RestartFailedMarker {
    param([string]$Text = '', [string]$Path = '')
    if (-not $Text) { $Text = $script:RestartFailedWords }
    if (-not $Path) { $Path = Get-RestartFailedMarkerPath }
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $dir -PathType Container)) { return $false }
    try { Assert-MachineHomeSafe -Path $dir } catch { return $false }
    try {
        [System.IO.File]::WriteAllText($Path, $Text)
        return $true
    } catch { return $false }
}

# A marker from an earlier run says nothing about this one.
function Clear-RestartFailedMarker {
    param([string]$Path = '')
    if (-not $Path) { $Path = Get-RestartFailedMarkerPath }
    try { if (Test-Path -LiteralPath $Path -PathType Leaf) { Remove-Item -LiteralPath $Path -Force } } catch { }
}

# ---- what an unfinished uninstall leaves behind (#64) ----
# The uninstall can fail half way: the service can be gone and the program files still there. The
# person must be told what is true, not "nothing was removed". The script records what it removed
# in one small file in the protected machine home (the same pattern as the stopped-service marker)
# and the uninstaller that ran it reads the words back and shows them.
function Get-UninstallStatePath {
    $c = Get-CanvasConst
    return (Join-Path (Join-Path $env:ProgramData $c.AppName) 'uninstall-state.marker')
}

# Records the state in plain words. The machine home is never created here: without one there was
# no installation to take away, so there is nothing to record.
# The machine home is written like every other machine-home write: the check comes first, and a
# folder that is not safe is never written to. The check does not throw here: this runs when the
# uninstall has already failed, and the failure must not become a different one.
function Set-UninstallState {
    param([string]$Text = '', [string]$Path = '')
    if (-not $Path) { $Path = Get-UninstallStatePath }
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $dir -PathType Container)) { return $false }
    try { Assert-MachineHomeSafe -Path $dir } catch { return $false }
    try {
        [System.IO.File]::WriteAllText($Path, $Text)
        return $true
    } catch { return $false }
}

# The words of the last state that was recorded, or '' when there is none (an uninstall that never
# ran, or one that failed before the machine home existed).
function Read-UninstallState {
    param([string]$Path = '')
    if (-not $Path) { $Path = Get-UninstallStatePath }
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '' }
    try { return ([System.IO.File]::ReadAllText($Path)).Trim() } catch { return '' }
}

# Removes the state of an earlier uninstall: it says nothing about this one.
function Clear-UninstallState {
    param([string]$Path = '')
    if (-not $Path) { $Path = Get-UninstallStatePath }
    try { if (Test-Path -LiteralPath $Path -PathType Leaf) { Remove-Item -LiteralPath $Path -Force } } catch { }
}

# The true state of an uninstall that did not finish, in plain words. $State says what is already
# gone and what the fans are doing:
#   Service  'none' (there was none), 'running' (it would not stop), 'stopped' or 'removed'
#   Fans     'unknown' (not known), 'back' (they are on the motherboard's own settings) or
#            'manual' (they may still be under canvas-rgb control)
#   Entry / Shortcut / Files / OpenRgb / Config: what this uninstall removed. Entry and Shortcut
#            are true when that one item went; Files, OpenRgb and Config are 'all' ($true for
#            Config) or 'some' when only part of it went.
# Pure: it says nothing about the disk.
# Returns the words, and whether anything was really removed: a service that was only stopped is
# not a removal, so the caller can still say that nothing was taken away.
function Get-UninstallStateReport {
    param([hashtable]$State = @{})
    $service = [string]$State['Service']
    $fans = [string]$State['Fans']
    $gone = @()
    if ($service -eq 'running') {
        $gone += 'the background service is still running'
    } elseif ($service -eq 'stopped') {
        $gone += 'the background service was stopped'
    } elseif ($service -eq 'removed') {
        $gone += 'the background service was removed'
    }
    # The fans are a stage of their own: stopping the service does not hand them back. Only
    # --restore-bios (or the knowledge that no fan was ever under canvas-rgb control) does, so
    # the words say the fans are back only then (#64).
    if ($fans -eq 'back') {
        $gone += 'your fans are back on your motherboard''s own settings'
    } elseif ($fans -eq 'manual') {
        $gone += 'your fans may still be under canvas-rgb control'
    }
    # Each item is named on its own, and a partial delete says so (#64).
    $files = [string]$State['Files']
    $openrgb = [string]$State['OpenRgb']
    if ($State['Entry']) { $gone += 'the Installed apps entry was removed' }
    if ($State['Shortcut']) { $gone += 'the Start menu shortcut was removed' }
    if ($files -eq 'all') { $gone += 'the program files were removed' }
    elseif ($files -eq 'some') { $gone += 'some of the program files were removed' }
    if ($openrgb -eq 'all') { $gone += 'the OpenRGB folder was removed' }
    elseif ($openrgb -eq 'some') { $gone += 'some of the OpenRGB folder was removed' }
    if ($State['SignalRgb']) { $gone += 'SignalRGB''s startup setting was put back' }
    $config = $State['Config']
    if ($config -eq 'some') { $gone += 'some of your canvas-rgb settings were removed' }
    elseif ($config) { $gone += 'your canvas-rgb settings were removed' }
    $removed = ($service -eq 'removed') -or [bool]$State['Entry'] -or [bool]$State['Shortcut'] `
        -or ($files -eq 'all') -or ($files -eq 'some') -or ($openrgb -eq 'all') -or ($openrgb -eq 'some') `
        -or [bool]$config -or [bool]$State['SignalRgb']
    # What the person is told to do depends on the fans: they cannot be handed back while they may
    # still be under canvas-rgb control.
    $tail = if ($fans -eq 'manual') {
        'Restart the PC, or fix the fan driver, then run the uninstall again.'
    } elseif ($removed) {
        'Run the uninstall again to finish.'
    } else {
        'Run the uninstall again.'
    }
    if ($gone.Count -eq 0) {
        $words = 'canvas-rgb was not removed: the uninstall stopped before anything was taken away.'
    } else {
        $head = if ($removed) { 'canvas-rgb was not removed cleanly: ' } else { 'canvas-rgb was not removed: ' }
        $words = $head + ($gone -join ', ') + '. ' + $tail
    }
    return [pscustomobject]@{ Words = $words; Removed = $removed }
}

# Stops the service (its shutdown hands the fans to BIOS) and the user processes that hold the binaries.
# Returns the log lines. A service that will not stop throws: nothing may be replaced under a live service.
# With -InstallDir it also stops every OpenRGB that runs from <InstallDir>\openrgb (#60).
#
# The OpenRGB plan is read FIRST, before anything is stopped: an OpenRGB whose path cannot be read
# is a refusal here, so "Nothing was changed" is true. A stop that does not complete is known only
# after the service and the app were stopped: the message then says exactly that, instead of
# claiming that nothing was changed.
# -CopiedNote says what is already in place (the Inno installer copies the new files before this
# runs), so a refusal that comes later does not claim that nothing was changed.
# -StoppedRunningService says that an EARLIER step of this same run stopped a running service (the
# Inno installer's PrepareToInstall does, before it copies the files). This step finds the service
# already stopped, so it cannot see that for itself: the refusal then says that canvas-rgb was
# stopped for the update, and the caller starts the service again if this run fails (#60).
# -Result is a hashtable the caller keeps: ServiceWasRunning is set once the service was stopped,
# so a failure can start it again only when this run stopped it.
function Stop-CanvasRgbRunning {
    param([string]$InstallDir = '', [string]$CopiedNote = '', [switch]$StoppedRunningService, [hashtable]$Result = @{})
    $out = @()
    $Result.ServiceWasRunning = $false
    # What is true when the refusal comes BEFORE anything is stopped: in Inno mode the new program
    # files are already in place, the OpenRGB folder was left as it was, and canvas-rgb is not
    # running (the Inno installer stopped it before it copied the files).
    $early = ''
    if ($CopiedNote) {
        $early = "$CopiedNote; the OpenRGB folder was left as it was"
        # What is known here is what THIS run did, never what the service is doing now: the
        # switch says the first step of this run stopped a running service, and its absence says
        # only that this run stopped nothing. It says nothing about a service that was already
        # stopped on purpose (#65).
        if ($StoppedRunningService) { $early += '; canvas-rgb was stopped for the update' }
        else { $early += '; this update did not stop canvas-rgb' }
        $early += '.'
    }
    # What is true once canvas-rgb was stopped.
    $lateState = (@($CopiedNote | Where-Object { $_ }) + 'canvas-rgb was stopped for the update') -join '; '
    $lateState += '.'

    # 1. The OpenRGB plan, before anything is stopped: a path that cannot be read means Setup
    #    cannot tell whether it holds files it must replace. Nothing has been changed yet.
    $blockers = @(Get-OpenRgbBlockers -InstallDir $InstallDir -State $early)
    if ($blockers.Count -gt 0) {
        throw (Get-OpenRgbRefusal -Rows $blockers -What 'is running and Setup cannot tell where it runs from, so it cannot tell whether it holds files that Setup must replace' -State $early)
    }

    # 2. The service: its shutdown hands the fans back to BIOS.
    $svc = Stop-CanvasRgbService
    $out += $svc.Lines
    $Result.ServiceWasRunning = [bool]$svc.WasRunning

    # 3. The daemon, the tray and the CLI.
    $out += Stop-CanvasRgbUserProcesses

    # 4. The bundled OpenRGB.
    $stop = Stop-BundledOpenRgb -InstallDir $InstallDir -State $lateState
    $out += $stop.Lines
    $late = @()
    if ($stop.Unreadable.Count -gt 0) { $late += $stop.Unreadable }
    if ($stop.Stuck.Count -gt 0) { $late += $stop.Stuck }
    if ($late.Count -gt 0) {
        # Known only now: canvas-rgb has been stopped, so the message must say what state the PC
        # is in. The service is started again by the caller, where that is safe.
        $why = if ($stop.Stuck.Count -gt 0) { "is running from '" + $stop.Stuck[0].Path + "' and would not close" }
               else { 'is running and Setup cannot tell where it runs from, so it cannot tell whether it holds files that Setup must replace' }
        throw (Get-OpenRgbRefusal -Rows $late -What $why -State $lateState)
    }
    return $out
}

# Seconds to wait before the second and the third try of a download.
$script:DownloadWaits = @(2, 5)

# Runs a download with its check, up to three times (#1170). A connection that drops can leave part of a
# file or a provider's own page behind, so a file that fails its check is downloaded again too. Every
# failure goes to the log; the last one is thrown.
function Invoke-DownloadTries {
    param([scriptblock]$Action, [string]$LogFile)
    for ($i = 0; ; $i++) {
        try { return (& $Action) }
        catch {
            if ($i -ge $script:DownloadWaits.Count) { throw }
            Write-Step "the download did not work, trying again: $($_.Exception.Message)" $LogFile
            Start-Sleep -Seconds $script:DownloadWaits[$i]
        }
    }
}

# Downloads the locked OpenRGB zip into OutDir and verifies its SHA-256. On a mismatch the file is deleted
# and this throws; nothing is extracted or run. Returns the zip path.
function Get-VerifiedOpenRgbZip {
    param($Lock, [string]$OutDir)
    $ProgressPreference = 'SilentlyContinue'   # the progress bar slows a download to a crawl in PowerShell 5.1
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
    $zip = Join-Path $OutDir $Lock.File
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $Lock.Url -OutFile $zip -UseBasicParsing
    $actual = Get-FileSha256Hex -Path $zip
    if ($actual -ne $Lock.Sha256.ToLowerInvariant()) {
        Remove-Item -LiteralPath $zip -Force
        throw "OpenRGB SHA-256 mismatch. expected $($Lock.Sha256) got $actual. Aborted; the download was deleted."
    }
    return $zip
}

# ---------------------------------------------------------------- Visual C++ runtime (#1098)
# The service, the daemon, the command line and the bundled OpenRGB need it. Setup fetches it from
# Microsoft only when it is missing.

$script:VcRedistUrl = 'https://aka.ms/vc14/vc_redist.x64.exe'

# Split out so a test can point it at its own folder.
function Get-SystemDir { return [Environment]::SystemDirectory }

# Every runtime file our programs and the bundled OpenRGB import, read from their import tables
# (a clean PC test, #559). tools\build-installer.ps1 fails when they need one that is not here.
$script:VcRuntimeDlls = 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll', 'msvcp140_codecvt_ids.dll'

function Get-VcRuntimeMissing {
    param([string]$SystemDir)
    return @($script:VcRuntimeDlls | Where-Object { -not (Test-Path -LiteralPath (Join-Path $SystemDir $_) -PathType Leaf) })
}

function Test-VcRuntimePresent {
    param([string]$SystemDir)
    return @(Get-VcRuntimeMissing -SystemDir $SystemDir).Count -eq 0
}

# The DLL names a Windows program file imports, delay loads included, read from its headers.
function Get-PeImports {
    param([string]$Path)
    $b = [System.IO.File]::ReadAllBytes($Path)
    if ($b.Length -lt 0x40 -or $b[0] -ne 0x4D -or $b[1] -ne 0x5A) { throw "not a program file: $Path" }
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    $opt = $pe + 24
    $sections = [BitConverter]::ToUInt16($b, $pe + 6)
    $first = $opt + [BitConverter]::ToUInt16($b, $pe + 20)
    $dirs = $opt + $(if ([BitConverter]::ToUInt16($b, $opt) -eq 0x20B) { 112 } else { 96 })
    $offset = {
        param([long]$rva)
        for ($i = 0; $i -lt $sections; $i++) {
            $s = $first + 40 * $i
            $va = [BitConverter]::ToUInt32($b, $s + 12)
            if ($rva -ge $va -and $rva -lt $va + [BitConverter]::ToUInt32($b, $s + 16)) { return [int]($rva - $va + [BitConverter]::ToUInt32($b, $s + 20)) }
        }
        throw "address outside every section in $Path"
    }
    # Import table (directory 1): 20-byte entries, name at +12. Delay imports (13): 32 bytes, name at +4.
    foreach ($table in @(@{ Dir = 1; Size = 20; Name = 12 }, @{ Dir = 13; Size = 32; Name = 4 })) {
        $rva = [BitConverter]::ToUInt32($b, $dirs + 8 * $table.Dir)
        if ($rva -eq 0) { continue }
        for ($at = (& $offset $rva); $true; $at += $table.Size) {
            $name = [BitConverter]::ToUInt32($b, $at + $table.Name)
            if ($name -eq 0) { break }
            $n = & $offset $name
            [System.Text.Encoding]::ASCII.GetString($b, $n, [Array]::IndexOf($b, [byte]0, $n) - $n)
        }
    }
}

# One line per Visual C++ runtime file a program or DLL under -Paths needs that setup neither
# installs nor finds beside it. Reading no file at all is a finding too.
function Get-VcRuntimeGaps {
    param([string[]]$Paths)
    $files = @(Get-ChildItem -LiteralPath $Paths -Recurse -File | Where-Object { '.exe', '.dll' -contains $_.Extension })
    if ($files.Count -eq 0) { return "no program files to read under $($Paths -join ', ')" }
    foreach ($f in $files) {
        foreach ($dll in @(Get-PeImports -Path $f.FullName)) {
            if ($dll -notmatch '^(vcruntime|msvcp|concrt|vccorlib|vcomp|vcamp|mfc)\d') { continue }
            if ($script:VcRuntimeDlls -contains $dll -or (Test-Path -LiteralPath (Join-Path $f.DirectoryName $dll))) { continue }
            "$($f.Name) needs $dll"
        }
    }
}

# Pure: Authenticode status text + certificate subject in, verdict out.
function Test-VcRedistSignature {
    param([string]$Status, [string]$Subject)
    if ($Status -ne 'Valid') { return [pscustomobject]@{ Ok = $false; Reason = "the signature is $Status, not Valid" } }
    $f = Get-SubjectFields $Subject
    if ($f -and @($f['CN']).Count -eq 1 -and @($f['O']).Count -eq 1 -and
        @($f['CN'])[0] -ceq 'Microsoft Corporation' -and @($f['O'])[0] -ceq 'Microsoft Corporation') {
        return [pscustomobject]@{ Ok = $true; Reason = '' }
    }
    return [pscustomobject]@{ Ok = $false; Reason = "it is signed by '$Subject', not by Microsoft" }
}

# The whole subject, read from the start: a quoted value ("" is a quote inside one) is one value,
# so text inside it is never read as a field. $null when the text does not parse to the end.
function Get-SubjectFields {
    param([string]$Subject)
    $rx = [regex]'\G\s*([A-Za-z0-9.]+)\s*=\s*("(?:[^"]|"")*"|[^",+;]*)\s*(?:[,+;]|$)'
    $fields = @{}
    $at = 0
    while ($at -lt $Subject.Length) {
        $m = $rx.Match($Subject, $at)
        if (-not $m.Success) { return $null }
        $v = $m.Groups[2].Value.Trim()
        if ($v.StartsWith('"')) { $v = $v.Substring(1, $v.Length - 2).Replace('""', '"') }
        $fields[$m.Groups[1].Value] = @($fields[$m.Groups[1].Value] | Where-Object { $null -ne $_ }) + $v
        $at += $m.Length
    }
    return $fields
}

# 1638: a newer runtime is already installed. 3010: installed, the PC must restart.
function Get-VcRedistOutcome {
    param([int]$ExitCode)
    if ($ExitCode -eq 0 -or $ExitCode -eq 1638) { return 'ok' }
    if ($ExitCode -eq 3010) { return 'reboot' }
    return 'fail'
}

# The next three are split out so a test can stand in for them: a test never downloads or runs it.
function Get-VcRedistDownload {
    param([string]$Path)
    $ProgressPreference = 'SilentlyContinue'   # the progress bar slows a download to a crawl in PowerShell 5.1
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $script:VcRedistUrl -OutFile $Path -UseBasicParsing -TimeoutSec 300
}

function Get-VcRedistFileSignature {
    param([string]$Path)
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    return [pscustomobject]@{ Status = [string]$sig.Status; Subject = $(if ($sig.SignerCertificate) { $sig.SignerCertificate.Subject } else { '' }) }
}

# A bounded wait: a silent update must never hang on it. $null when it has not finished; it is left
# running, because killing an installer half way can break what it installs.
function Invoke-VcRedist {
    param([string]$Path)
    # token: Setup's own administrator token. Microsoft's installer, signature checked; not the daemon.
    $p = Start-Process -FilePath $Path -ArgumentList '/install', '/quiet', '/norestart' -PassThru
    $null = $p.Handle   # without this, ExitCode reads back empty
    if (-not $p.WaitForExit(15 * 60 * 1000)) { return $null }
    return $p.ExitCode
}

# Returns 0, 3010 (restart), the failing exit code of Microsoft's installer, or one of ours, which
# the .iss turns into words: 20001 no download, 20002 not signed by Microsoft, 20003 still running,
# 20004 files still missing after it.
function Install-VcRuntime {
    param([string]$OutDir, [string]$LogFile)
    if (Test-VcRuntimePresent -SystemDir (Get-SystemDir)) { Write-Step 'Visual C++ runtime already installed' $LogFile; return 0 }
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
    $exe = Join-Path $OutDir 'vc_redist.x64.exe'
    Write-Step "downloading $script:VcRedistUrl" $LogFile
    # Held from the check to the end of the run: nobody can write to or delete it, so the file
    # that was checked is the file that runs.
    $try = @{ Held = $null; Code = 20001 }
    try {
        Invoke-DownloadTries -LogFile $LogFile -Action {
            $try.Code = 20001
            Get-VcRedistDownload -Path $exe
            $try.Code = 1
            $try.Held = [System.IO.File]::Open($exe, 'Open', 'Read', 'Read')
            $ok = $false
            try {
                $sig = Get-VcRedistFileSignature -Path $exe
                $v = Test-VcRedistSignature -Status $sig.Status -Subject $sig.Subject
                $ok = $v.Ok
                if (-not $ok) { $try.Code = 20002; throw "the file ($($try.Held.Length) bytes) was refused and not run: $($v.Reason)" }
            } finally { if (-not $ok) { $try.Held.Dispose() } }
        } | Out-Null
    } catch { Write-Step "the download failed: $($_.Exception.Message)" $LogFile; return $try.Code }
    try { $code = Invoke-VcRedist -Path $exe } finally { $try.Held.Dispose() }
    if ($null -eq $code) { Write-Step "Microsoft's installer did not finish in 15 minutes and was left running" $LogFile; return 20003 }
    Write-Step "Visual C++ runtime installer exit code $code" $LogFile
    # A success code is not the files: they are looked for again.
    if ((Get-VcRedistOutcome -ExitCode $code) -ne 'fail') {
        $missing = Get-VcRuntimeMissing -SystemDir (Get-SystemDir)
        if (@($missing).Count -gt 0) { Write-Step "still missing after the install: $($missing -join ', ')" $LogFile; return 20004 }
    }
    switch (Get-VcRedistOutcome -ExitCode $code) {
        'ok' { return 0 }
        'reboot' { return 3010 }
        default { return $code }
    }
}

# ---------------------------------------------------------------- setup report (#1099)

# Removes names, paths, addresses, ids and devices from a log before a person posts it. Errs toward
# removing: a lost word costs a question, a kept name cannot be taken back. Step 2's shared rules
# replace these.
function ConvertTo-ScrubbedText {
    param([string]$Text, [string[]]$Names = @())
    $ic = [System.Text.RegularExpressions.RegexOptions]::IgnoreCase
    # Path separators: \ , / and the doubled \\ of JSON.
    $sep = '(?:\\+|/+)'
    # A user name and password in any address, the JSON form http:\/\/ included. Before emails: the
    # end of a password and a host look like one.
    $t = [regex]::Replace($Text, '(?<=:(?:\\?/){2})[^/\\\s"'']*@', '<credentials>@')
    # A network path goes whole, before any other rule can cut it up: a share and the folders under it
    # can hold any name, spaces included, so all of it goes up to a character no path has. "\\" is one
    # when something other than a path comes before it: a drive ("C:\\" in JSON) or a folder name does
    # not. "//" needs a share, and after ":" only file: counts, so web addresses and comments stay.
    $lead = '(?:(?<=^|[\s"''=(\[<,;:|{])(?<!(?<![A-Za-z])[A-Za-z]:)(?<lead>\\{4}|\\{2})|(?<=^|[\s"''=(\[<,;|{]|file:)(?<lead>//)(?=[^/\\\s]+/))'
    $server = '[\p{L}\p{Nd}_][^\\/\s"''<>\]),;|]*'
    $rest = '(?:(?<sep>\\{1,4}|/)[^"<>|:*?\r\n]*)?'
    $t = [regex]::Replace($t, "$lead$server$rest", {
        param($m)
        $out = $m.Groups['lead'].Value + '<server>'
        if ($m.Groups['sep'].Success) { $out += $m.Groups['sep'].Value + '<share>' }
        return $out
    }, [System.Text.RegularExpressions.RegexOptions]'IgnoreCase, Multiline')
    # A company's OneDrive folder carries its name.
    $t = [regex]::Replace($t, '(?<=OneDrive - )[^\\/\r\n"''|:*?]+', '<company>', $ic)
    $t = [regex]::Replace($t, '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}', '<email>')
    # \\?\ device and interface paths (not \\?\C:\ long paths, which the rules below cover), and instance ids.
    $t = [regex]::Replace($t, '\\{2,4}\?\\{1,2}(?![A-Za-z]:)[^\s"'']*', '<device>')
    $t = [regex]::Replace($t, '\b(?:USB|HID|USBSTOR|BTHENUM|SWD|DISPLAY)(?:\\{1,2}|#)[^\s"'',;]+', '<device>', $ic)
    $t = [regex]::Replace($t, '\bS-1-(?:5-21|12-1)(?:-\d+)+', '<sid>')
    $t = [regex]::Replace($t, '\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b', '<mac>', $ic)
    $t = [regex]::Replace($t, '(?<![\w:])(?:(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}|(?:[0-9a-f]{1,4}:){1,6}:(?:[0-9a-f]{1,4}(?::[0-9a-f]{1,4}){0,6})?)(?:%\w+)?(?![\w:])', '<ip>', $ic)
    $octet = '(?:25[0-5]|2[0-4]\d|1?\d?\d)'
    # Numbers after "...ersion:" are a file's version, which a report needs.
    $version = '(?<!ersion(?: of (?:our|existing) file)?\s*[:=]?\s*"?v?)'
    $t = [regex]::Replace($t, "(?<![\d.])$version(?!127\.|0\.0\.0\.0)(?:$octet\.){3}$octet(?![\d]|\.\d)", '<ip>', $ic)
    # Longest first, so "Jane Doe" goes before "Jane". Whole words only.
    foreach ($n in @($Names | Where-Object { $_ -and $_.Trim().Length -ge 2 } | Sort-Object Length -Descending)) {
        $t = [regex]::Replace($t, '(?<![\p{L}\p{Nd}])' + [regex]::Escape($n.Trim()) + '(?![\p{L}\p{Nd}])', '<name>', $ic)
    }
    # Any profile folder, listed or not: other accounts and 8.3 short names.
    $t = [regex]::Replace($t, "(?<=${sep}Users${sep})(?!<name>|Public(?![\w ])|Default(?![\w ]))[^\\/\r\n`"<>|:*?]+", '<name>', $ic)
    return $t
}

# True when the desktop's shell runs in this session as the same account: it opens things as the
# signed-in person, even when an administrator program asks. Run as another account, what that
# account asks the shell to open may not show. Split out so a test can say which it is.
function Test-SessionShell {
    $session = (Get-Process -Id $PID).SessionId
    $me = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    foreach ($p in Get-CimInstance -ClassName Win32_Process -Filter "Name='explorer.exe'" -ErrorAction SilentlyContinue) {
        if ($p.SessionId -eq $session -and ($p | Invoke-CimMethod -MethodName GetOwnerSid).Sid -eq $me) { return $true }
    }
    return $false
}

# The few lines of a setup log that say why it failed, short enough for Setup's pages: from the last
# line with FAILED: or STOP:, else the end of the log.
function Get-LogReason {
    param([string]$Path)
    $where = 'The whole log is kept in %ProgramData%\canvas-rgb\logs\setup.'
    $lines = @()
    if (Test-Path -LiteralPath $Path) { $lines = @([System.IO.File]::ReadAllLines($Path) | Where-Object { $_.Trim() }) }
    if ($lines.Count -eq 0) { return $where }
    $first = [Math]::Max(0, $lines.Count - 4)
    for ($i = $lines.Count - 1; $i -ge 0; $i--) {
        if ($lines[$i] -cmatch 'FAILED:|STOP:') { $first = $i; break }
    }
    $text = @($lines[$first..($lines.Count - 1)] | Select-Object -First 4) -join "`r`n"
    if ($text.Length -gt 400) { $text = $text.Substring(0, 400) + '...' }
    return "$text`r`n$where"
}

# ---------------------------------------------------------------- program name and version (#1110)

# One line per program that does not say "canvas-rgb" and this version in its file properties.
# Windows shows them, and code signing requires them. Used by tools\build-installer.ps1.
function Get-ProgramVersionProblems {
    param([string[]]$Paths, [string]$Version)
    foreach ($p in $Paths) {
        $v = (Get-Item -LiteralPath $p).VersionInfo
        if ($v.ProductName -cne 'canvas-rgb' -or $v.ProductVersion -cne $Version) {
            "$(Split-Path -Leaf $p): ProductName [$($v.ProductName)], ProductVersion [$($v.ProductVersion)], expected canvas-rgb $Version"
        }
    }
}

# ---------------------------------------------------------------- detection (read-only, used by the Inno wizard)

# Uninstall-key entries whose DisplayName matches -NameLike. Roots are registry paths (tests pass HKCU temp keys).
function Get-UninstallEntries {
    param([string[]]$Roots, [string]$NameLike)
    foreach ($root in $Roots) {
        if (-not (Test-Path -LiteralPath $root)) { continue }
        foreach ($k in Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue) {
            $p = Get-ItemProperty -LiteralPath $k.PSPath -ErrorAction SilentlyContinue
            if ($p -and $p.PSObject.Properties['DisplayName'] -and ([string]$p.DisplayName) -like $NameLike) {
                [pscustomobject]@{
                    DisplayName     = [string]$p.DisplayName
                    InstallLocation = $(if ($p.PSObject.Properties['InstallLocation']) { [string]$p.InstallLocation } else { '' })
                }
            }
        }
    }
}

function Get-DefaultUninstallRoots {
    return @('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
             'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall',
             'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall')
}

# PawnIO, judged the way canvas-svc itself finds it (crates/canvas-svc/src/pawnio.rs): PawnIOLib.dll in the PawnIO
# folder (CANVAS_RGB_PAWNIO_HOME, else C:\Program Files\PawnIO) and the module files in its modules\ folder:
# LpcIO for the fan chip, and the CPU temperature module of this processor's maker (-Intel).
# The Windows driver registration and the Uninstall entry are the extra signals. Pure given its inputs.
#   State: Ready        driver registered, PawnIOLib.dll found, every module this processor needs present
#          NeedsModules driver registered, PawnIOLib.dll found, a module file is missing (Missing names them)
#          NotFound     anything else (including a half-removed install)
function Get-PawnIoStatus {
    param([string[]]$HomeCandidates = @(), [bool]$DriverRegistered, [bool]$Intel = $false)
    $c = $script:CanvasConst
    $home_ = $null
    foreach ($h in $HomeCandidates) {
        if ($h -and (Test-Path -LiteralPath (Join-Path $h $c.PawnIoLib) -PathType Leaf)) { $home_ = $h; break }
    }
    $missing = @()
    if ($home_) {
        $otherMaker = $(if ($Intel) { 'AMDFamily17.bin' } else { 'IntelMSR.bin' })
        foreach ($m in @($c.PawnIoModules | Where-Object { $_ -ne $otherMaker })) {
            if (-not (Test-Path -LiteralPath (Join-Path (Join-Path $home_ 'modules') $m) -PathType Leaf)) { $missing += $m }
        }
    }
    $state = 'NotFound'
    if ($DriverRegistered -and $home_) { $state = $(if ($missing.Count -eq 0) { 'Ready' } else { 'NeedsModules' }) }
    [pscustomobject]@{ State = $state; Home = $home_; Missing = @($missing); DriverRegistered = $DriverRegistered }
}

# The real inputs for Get-PawnIoStatus, in the same order the app tries them.
function Get-PawnIoStatusNow {
    param([string[]]$UninstallRoots = (Get-DefaultUninstallRoots))
    $c = $script:CanvasConst
    $cands = @()
    if ($env:CANVAS_RGB_PAWNIO_HOME) { $cands += $env:CANVAS_RGB_PAWNIO_HOME }
    foreach ($e in @(Get-UninstallEntries -Roots $UninstallRoots -NameLike 'PawnIO')) { if ($e.InstallLocation) { $cands += $e.InstallLocation } }
    $cands += (Join-Path $env:ProgramFiles 'PawnIO')
    $drv = Test-Path -LiteralPath $c.PawnIoDriverKey
    # Windows sets this for every process, e.g. "Intel64 Family 6 Model 154 Stepping 3, GenuineIntel".
    $intel = ([string]$env:PROCESSOR_IDENTIFIER) -like '*GenuineIntel*'
    return (Get-PawnIoStatus -HomeCandidates $cands -DriverRegistered $drv -Intel $intel)
}

function Test-SignalRgbProcessName {
    param([string]$Name)
    return ($Name -match '^(?i)SignalRgb')
}

# SignalRGB facts. Pure given its inputs.
#   Installed   its Windows service exists, or an Uninstall entry named SignalRgb, or %LOCALAPPDATA%\VortxEngine exists
#   AutoStarts  the service is set to Automatic, or a Run value / Startup shortcut of it exists (Find-SignalRgbAutostart)
#   Running     a process named SignalRgb* is running
#   LeftFiles   other files in the Startup folder with its name, which setup leaves alone
function Get-SignalRgbStatus {
    param($ServiceInfo, [object[]]$UninstallEntries = @(), [string]$LocalAppData = '',
          [hashtable]$RunValues = @{}, [string[]]$StartupFiles = @(), [string[]]$ProcessNames = @())
    $st = if ($ServiceInfo) { [string]$ServiceInfo.StartType } else { '' }
    $found = Find-SignalRgbAutostart -RunValues $RunValues -StartupFiles $StartupFiles -ServiceStartType $st -ServiceName $(if ($ServiceInfo) { [string]$ServiceInfo.Name } else { '' })
    $vortx = ($LocalAppData -ne '') -and (Test-Path -LiteralPath (Join-Path $LocalAppData 'VortxEngine'))
    $installed = [bool]$ServiceInfo -or (@($UninstallEntries).Count -gt 0) -or $vortx
    $auto = ($st -eq 'Automatic') -or (@($found.RunValues).Count -gt 0) -or (@($found.StartupFiles).Count -gt 0)
    $running = @($ProcessNames | Where-Object { Test-SignalRgbProcessName -Name $_ }).Count -gt 0
    [pscustomobject]@{ Installed = $installed; AutoStarts = ($installed -and $auto); Running = $running; LeftFiles = $found.LeftFiles }
}

function Get-SignalRgbStatusNow {
    $sg = Get-SignalRgbServiceInfo
    return (Get-SignalRgbStatus -ServiceInfo $sg `
        -UninstallEntries @(Get-UninstallEntries -Roots (Get-DefaultUninstallRoots) -NameLike '*SignalRgb*') `
        -LocalAppData $env:LOCALAPPDATA -RunValues (Get-RunValueTable) -StartupFiles (Get-UserStartupFiles) `
        -ProcessNames @(Get-Process -ErrorAction SilentlyContinue | ForEach-Object { $_.ProcessName }))
}

# Closes the SignalRGB program (tray app, launcher) so it lets go of the lights. Only called when the user ticked the box.
function Stop-SignalRgbApp {
    $out = @()
    foreach ($p in Get-Process -ErrorAction SilentlyContinue) {
        if (Test-SignalRgbProcessName -Name $p.ProcessName) {
            $p | Stop-Process -Force -ErrorAction SilentlyContinue
            $out += "  closed running $($p.ProcessName)"
        }
    }
    return $out
}

# ---------------------------------------------------------------- hardening: elevated code that touches user-writable paths

# The first path in the chain (the path itself, then each existing ancestor up to the drive root) that is a
# junction or symbolic link, or $null when the whole chain is plain folders and files.
function Get-ReparseInChain {
    param([string]$Path)
    $p = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
    while ($p -and $p -notmatch '^[A-Za-z]:$') {
        $attrs = Get-PathAttributesIfThere -Path $p
        if ($null -ne $attrs -and ($attrs -band [System.IO.FileAttributes]::ReparsePoint)) { return $p }
        $parent = [System.IO.Path]::GetDirectoryName($p)
        if (-not $parent -or $parent -eq $p) { break }
        $p = $parent
    }
    return $null
}

# Every junction or symbolic link inside Root, found without descending into any of them.
function Find-ReparseEntries {
    param([string]$Root)
    $found = New-Object System.Collections.Generic.List[string]
    $stack = New-Object System.Collections.Generic.Stack[string]
    $stack.Push($Root)
    while ($stack.Count -gt 0) {
        $dir = $stack.Pop()
        foreach ($e in [System.IO.Directory]::EnumerateFileSystemEntries($dir)) {
            $a = [System.IO.File]::GetAttributes($e)
            if ($a -band [System.IO.FileAttributes]::ReparsePoint) { $found.Add($e); continue }
            if ($a -band [System.IO.FileAttributes]::Directory) { $stack.Push($e) }
        }
    }
    return $found.ToArray()
}

# Deletes a folder tree that an unprivileged user could have rigged. Refuses, and deletes NOTHING, when the
# folder or any parent of it, or anything inside it, is a junction or symbolic link.
#
# The deletion itself works through handles, never through names alone. Each folder is opened with
# FILE_FLAG_OPEN_REPARSE_POINT and held WITHOUT delete sharing while its entries are handled, so the folder
# cannot be renamed or deleted from under the open handle. Each entry is then opened the same way, its
# attributes are read from the opened handle (a junction swapped in after the scan reads as a reparse point
# there and stops the delete), and it is deleted through that handle. Where the opened entry really is comes from
# its handle too: when a folder anywhere above it was swapped for a junction, that is another path, and nothing is
# deleted there. The optional BeforeEntry hook runs just before an entry is opened; nothing in production passes
# one, the tests use it to swap a folder at the worst moment.
function Initialize-NativeTreeDelete {
    if ('CanvasRgb.NativeTreeDelete' -as [type]) { return }
    Add-Type -Namespace CanvasRgb -Name NativeTreeDelete -MemberDefinition @'
[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential, Pack=8)]
struct FILE_BASIC_INFO {
    public long CreationTime; public long LastAccessTime; public long LastWriteTime; public long ChangeTime;
    public uint FileAttributes;
}
[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential, Pack=4)]
struct FILE_DISPOSITION_INFO { public byte DeleteFile; }
[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential, Pack=4)]
struct FILE_DISPOSITION_INFO_EX { public uint Flags; }
[System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError=true, CharSet=System.Runtime.InteropServices.CharSet.Unicode)]
static extern System.IntPtr CreateFileW(string p, uint access, uint share, System.IntPtr sec, uint disp, uint flags, System.IntPtr tmpl);
[System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError=true)] static extern bool CloseHandle(System.IntPtr h);
[System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError=true, CharSet=System.Runtime.InteropServices.CharSet.Unicode)]
static extern uint GetFinalPathNameByHandleW(System.IntPtr h, System.Text.StringBuilder path, uint len, uint flags);
[System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError=true, CharSet=System.Runtime.InteropServices.CharSet.Unicode)]
static extern uint GetLongPathNameW(string path, System.Text.StringBuilder longPath, uint len);
[System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError=true)] static extern bool GetFileInformationByHandle(System.IntPtr h, byte[] info);
[System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint="SetFileInformationByHandle", SetLastError=true)]
static extern bool SetBasicInfo(System.IntPtr h, int cls, ref FILE_BASIC_INFO info, uint len);
[System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint="SetFileInformationByHandle", SetLastError=true)]
static extern bool SetDispInfo(System.IntPtr h, int cls, ref FILE_DISPOSITION_INFO info, uint len);
[System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint="SetFileInformationByHandle", SetLastError=true)]
static extern bool SetDispInfoEx(System.IntPtr h, int cls, ref FILE_DISPOSITION_INFO_EX info, uint len);
public static System.IntPtr OpenPath(string p, uint access) {
    System.IntPtr h = CreateFileW(p, access, 3, System.IntPtr.Zero, 3, 0x00200000 | 0x02000000, System.IntPtr.Zero);
    if (h == new System.IntPtr(-1)) throw new System.ComponentModel.Win32Exception(System.Runtime.InteropServices.Marshal.GetLastWin32Error(), "CreateFile failed for " + p);
    return h;
}
public static string GetAttrs(System.IntPtr h) {
    byte[] b = new byte[52];
    if (!GetFileInformationByHandle(h, b)) throw new System.ComponentModel.Win32Exception(System.Runtime.InteropServices.Marshal.GetLastWin32Error());
    return System.BitConverter.ToUInt32(b, 0).ToString();   // text, not a number: the Windows PowerShell 5.1 binder dies on numeric returns from Add-Type
}
public static string GetRealPath(System.IntPtr h) {
    System.Text.StringBuilder b = new System.Text.StringBuilder(32768);
    uint n = GetFinalPathNameByHandleW(h, b, (uint)b.Capacity, 2);   // 2: named by its volume, so a drive letter's meaning and a RAM disk without one play no part
    if (n == 0 || n >= b.Capacity) throw new System.ComponentModel.Win32Exception(System.Runtime.InteropServices.Marshal.GetLastWin32Error());
    return b.ToString();
}
public static string GetLongName(string p) {
    System.Text.StringBuilder b = new System.Text.StringBuilder(32768);
    uint n = GetLongPathNameW(p, b, (uint)b.Capacity);
    return (n == 0 || n >= b.Capacity) ? p : b.ToString();
}
public static void Close(System.IntPtr h) { CloseHandle(h); }
public static void ClearReadOnly(System.IntPtr h, uint attrs) {
    FILE_BASIC_INFO i = new FILE_BASIC_INFO(); i.CreationTime = -1; i.LastAccessTime = -1; i.LastWriteTime = -1; i.ChangeTime = -1; i.FileAttributes = attrs & ~1u; if (i.FileAttributes == 0) i.FileAttributes = 0x80;
    if (!SetBasicInfo(h, 0, ref i, (uint)System.Runtime.InteropServices.Marshal.SizeOf(i))) throw new System.ComponentModel.Win32Exception(System.Runtime.InteropServices.Marshal.GetLastWin32Error(), "SetFileInformationByHandle(BasicInfo) failed");
}
// DELETE | POSIX_SEMANTICS: the name is gone at once, also while a program that shares deleting (a virus scanner,
// the indexer) still has the file open, so its folder can go too. File systems without it get the older call.
public static void MarkDelete(System.IntPtr h) {
    FILE_DISPOSITION_INFO_EX x = new FILE_DISPOSITION_INFO_EX(); x.Flags = 3;
    if (SetDispInfoEx(h, 21, ref x, (uint)System.Runtime.InteropServices.Marshal.SizeOf(x))) return;
    FILE_DISPOSITION_INFO i = new FILE_DISPOSITION_INFO(); i.DeleteFile = 1;
    if (!SetDispInfo(h, 4, ref i, (uint)System.Runtime.InteropServices.Marshal.SizeOf(i))) throw new System.ComponentModel.Win32Exception(System.Runtime.InteropServices.Marshal.GetLastWin32Error(), "SetFileInformationByHandle(Disposition) failed");
}
'@
}

function ConvertTo-LongPath {
    param([string]$Path)
    if ($Path.StartsWith('\\?\')) { return $Path }
    $p = [System.IO.Path]::GetFullPath($Path)
    if ($p.StartsWith('\\')) { return '\\?\UNC\' + $p.Substring(2) }
    return '\\?\' + $p
}
function ConvertFrom-LongPath {
    param([string]$Path)
    if ($Path.StartsWith('\\?\UNC\')) { return '\\' + $Path.Substring(8) }
    if ($Path.StartsWith('\\?\')) { return $Path.Substring(4) }
    return $Path
}

# Opens one entry the safe way: through its own handle, the link itself when it is a link, and with no delete
# sharing, so nobody else can delete or rename it while this handle is held. DELETE | READ_ATTRIBUTES |
# WRITE_ATTRIBUTES, and no read right: a program that shares only deleting would refuse that one.
function Open-TreeDeleteHandle {
    param([string]$Path)
    try { return [CanvasRgb.NativeTreeDelete]::OpenPath($Path, [uint32]0x10180) }
    catch { throw "STOP: '$(ConvertFrom-LongPath $Path)' could not be opened for deleting ($($_.Exception.Message)). Stopped." }
}

# Where a \\?\ path is when no folder on it is a link: where its drive or share really is (also through subst or a
# mapped drive), then its long name. Worked out from the path before anything in the tree is opened.
function Get-ExpectedRealPath {
    param([string]$LongPath)
    $top = [regex]::Match($LongPath, '^\\\\\?\\(UNC\\[^\\]+\\[^\\]+|[A-Za-z]:)').Value
    if (-not $top) { throw "STOP: '$(ConvertFrom-LongPath $LongPath)' is not a folder on a drive or a share. Stopped." }
    try { $h = [CanvasRgb.NativeTreeDelete]::OpenPath("$top\", [uint32]0x80) }
    catch { throw "STOP: '$(ConvertFrom-LongPath $top)' could not be opened ($($_.Exception.Message)). Stopped." }
    try { $at = [CanvasRgb.NativeTreeDelete]::GetRealPath($h) } finally { [CanvasRgb.NativeTreeDelete]::Close($h) }
    return $at.TrimEnd('\') + [CanvasRgb.NativeTreeDelete]::GetLongName($LongPath).Substring($top.Length)
}

function Remove-UserTreeNoFollow {
    param([string]$Root, [scriptblock]$BeforeEntry)
    if (-not (Test-Path -LiteralPath $Root)) { return }
    $bad = Get-ReparseInChain -Path $Root
    if ($bad) { throw "STOP: '$bad' is a junction or symbolic link, so '$Root' was not deleted. Check it yourself and remove or fix it." }
    $inside = @(Find-ReparseEntries -Root $Root)
    if ($inside.Count -gt 0) { throw "STOP: '$($inside[0])' inside '$Root' is a junction or symbolic link, so nothing was deleted. Check it yourself and remove or fix it." }
    Initialize-NativeTreeDelete
    $del = {
        param($p, $real, $self)
        if ($BeforeEntry) { & $BeforeEntry (ConvertFrom-LongPath $p) }
        $h = Open-TreeDeleteHandle -Path $p
        try {
            $attrs = [uint32][CanvasRgb.NativeTreeDelete]::GetAttrs($h)
            if ($attrs -band 0x400) { throw "STOP: '$(ConvertFrom-LongPath $p)' became a junction or symbolic link while deleting. Stopped." }
            $is = [CanvasRgb.NativeTreeDelete]::GetRealPath($h)
            if ($is -ine $real) { throw "STOP: '$(ConvertFrom-LongPath $p)' leads somewhere else through a junction or symbolic link above it. Stopped." }
            if ($attrs -band 0x10) {
                foreach ($e in @([System.IO.Directory]::EnumerateFileSystemEntries($p))) {
                    & $self $e ($real + '\' + [System.IO.Path]::GetFileName($e)) $self
                }
            }
            if ($attrs -band 0x1) { [CanvasRgb.NativeTreeDelete]::ClearReadOnly($h, [uint32]$attrs) }
            [CanvasRgb.NativeTreeDelete]::MarkDelete($h)
        } finally { [CanvasRgb.NativeTreeDelete]::Close($h) }
    }
    $long = (ConvertTo-LongPath $Root).TrimEnd('\')
    & $del $long (Get-ExpectedRealPath $long) $del
}

# May this recorded Startup shortcut be moved back? Both ends must be exactly where setup put them: the shortcut
# directly inside the user's Startup folder, its backup directly inside %APPDATA%\canvas-rgb\signalrgb-startup-backup,
# same file name, .lnk only, and no junction or symbolic link anywhere on either path. Pure apart from reading the disk.
function Test-StartupRestoreEntry {
    param([string]$OriginalPath, [string]$BackupPath, [string]$StartupDir, [string]$BackupDir)
    $no = { param($why) [pscustomobject]@{ Ok = $false; Reason = $why } }
    foreach ($v in $OriginalPath, $BackupPath, $StartupDir, $BackupDir) {
        if ([string]::IsNullOrWhiteSpace($v) -or $v -notmatch '^[A-Za-z]:\\') { return (& $no "not an absolute path: '$v'") }
    }
    $o = [System.IO.Path]::GetFullPath($OriginalPath); $b = [System.IO.Path]::GetFullPath($BackupPath)
    $sd = [System.IO.Path]::GetFullPath($StartupDir).TrimEnd('\'); $bd = [System.IO.Path]::GetFullPath($BackupDir).TrimEnd('\')
    if ([System.IO.Path]::GetExtension($o) -ne '.lnk' -or [System.IO.Path]::GetExtension($b) -ne '.lnk') { return (& $no 'only .lnk shortcuts are restored') }
    if ([System.IO.Path]::GetDirectoryName($o) -ine $sd) { return (& $no "the shortcut is not directly inside the Startup folder '$sd'") }
    if ([System.IO.Path]::GetDirectoryName($b) -ine $bd) { return (& $no "the backup is not directly inside '$bd'") }
    if ([System.IO.Path]::GetFileName($o) -ine [System.IO.Path]::GetFileName($b)) { return (& $no 'the backup and the shortcut have different names') }
    foreach ($p in $o, $b) {
        try { $bad = Get-ReparseInChain -Path $p } catch { return (& $no $_.Exception.Message) }
        if ($bad) { return (& $no "'$bad' is a junction or symbolic link") }
    }
    if (-not (Test-Path -LiteralPath $b -PathType Leaf)) { return (& $no 'the backup file is gone') }
    if (Test-Path -LiteralPath $o) { return (& $no 'a file already sits at the shortcut path') }
    return [pscustomobject]@{ Ok = $true; Reason = '' }
}

# ---------------------------------------------------------------- PawnIO installer: pinned signer and a protected copy

# The signer of the official PawnIO release. Read from the real PawnIO_setup.exe of release 2.2.0
# (github.com/namazso/PawnIO.Setup, asset SHA-256 1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032,
# matching GitHub's digest): subject E=admin@namazso.eu, CN=namazso.eu, O=namazso, L=Debrecen, C=HU; certificate
# thumbprint F380DCC9F706E2756A5047B832FFE719E1BC35F5, issued by GLOBALTRUST 2015 CODESIGNING 1, valid until 2027-08-05.
# The same certificate signs the already-installed PawnIO uninstall.exe, PawnIOUtil.exe and PawnIOLib.dll.
# The pin is the subject (CN, O, C), not the thumbprint, so a renewed certificate of the same publisher still passes.
$script:PawnIoSigner = @{ Cn = 'namazso.eu'; O = 'namazso'; C = 'HU'; Thumbprint = 'F380DCC9F706E2756A5047B832FFE719E1BC35F5' }

function Get-SubjectField {
    param([string]$Subject, [string]$Field)
    $m = [regex]::Match($Subject, "(?:^|,\s*)$Field=(?:""([^""]*)""|([^,]*))")
    if (-not $m.Success) { return '' }
    return $(if ($m.Groups[1].Success) { $m.Groups[1].Value } else { $m.Groups[2].Value }).Trim()
}

# Pure: Authenticode status text + certificate subject in, verdict out.
function Test-PawnIoSignature {
    param([string]$Status, [string]$Subject)
    $p = $script:PawnIoSigner
    if ($Status -ne 'Valid') { return [pscustomobject]@{ Ok = $false; Reason = "the signature is $Status, not Valid" } }
    $cn = Get-SubjectField $Subject 'CN'; $o = Get-SubjectField $Subject 'O'; $c = Get-SubjectField $Subject 'C'
    if ($cn -ceq $p.Cn -and $o -ceq $p.O -and $c -ceq $p.C) { return [pscustomobject]@{ Ok = $true; Reason = '' } }
    return [pscustomobject]@{ Ok = $false; Reason = "it is signed by '$Subject', not by the PawnIO publisher (CN=$($p.Cn), O=$($p.O), C=$($p.C))" }
}

function Test-PawnIoInstallerFile {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return [pscustomobject]@{ Ok = $false; Reason = "not found: $Path" } }
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    $subj = $(if ($sig.SignerCertificate) { $sig.SignerCertificate.Subject } else { '' })
    return (Test-PawnIoSignature -Status ([string]$sig.Status) -Subject $subj)
}

# Copies the installer the user picked into a new folder under StagingRoot (inside the protected %ProgramData%\canvas-rgb,
# which ordinary users cannot write to), reading the source once. Returns the copy's path. The caller verifies and runs
# THE COPY, so the user cannot swap the file between the check and the run.
# The source is checked first (no link, pinned signature), so an elevated setup never copies a file the user could
# not read, such as an admin-only file, into the staging folder. The staging folder is SYSTEM and Administrators only.
function New-AdminOnlyDirectorySecurity {
    $sec = New-Object System.Security.AccessControl.DirectorySecurity
    $sec.SetAccessRuleProtection($true, $false)
    foreach ($sid in 'S-1-5-18', 'S-1-5-32-544') {
        $id = New-Object System.Security.Principal.SecurityIdentifier($sid)
        $sec.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($id, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')))
    }
    return $sec
}

function Copy-PawnIoToStaging {
    param([string]$Source, [string]$StagingRoot, [switch]$NoAcl)
    $item = Get-Item -LiteralPath $Source -Force -ErrorAction Stop
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) { throw "the PawnIO installer path is a link: $Source" }
    $pre = Test-PawnIoInstallerFile -Path $Source
    if (-not $pre.Ok) { throw "PawnIO installer refused before copying: $($pre.Reason)" }
    $dir = Join-Path $StagingRoot ('pawnio-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    if (-not $NoAcl) { Set-Acl -LiteralPath $dir -AclObject (New-AdminOnlyDirectorySecurity) }
    $dest = Join-Path $dir 'PawnIO_setup.exe'
    $in = [System.IO.File]::Open($Source, 'Open', 'Read', 'Read')
    try {
        $out = [System.IO.File]::Open($dest, 'CreateNew', 'Write', 'None')
        try { $in.CopyTo($out) } finally { $out.Dispose() }
    } finally { $in.Dispose() }
    return $dest
}

# ---------------------------------------------------------------- install folder guard (#46)
# SYSTEM runs code from the install folder (the service, OpenRGB, the installer scripts), so the folder
# must be one only administrators can change. These functions take a "reader" (what is on disk) and an
# "applier" (what changes it) as hashtables of scriptblocks, so the tests run them on fakes. The real
# ones are New-InstallDirReader and New-InstallDirApplier. Nothing here deletes, renames or adopts a file.

# Write-class rights on an entry: FILE_WRITE_DATA/ADD_FILE (0x2), FILE_APPEND_DATA/ADD_SUBDIRECTORY (0x4),
# FILE_WRITE_EA (0x10), FILE_DELETE_CHILD (0x40), FILE_WRITE_ATTRIBUTES (0x100), DELETE (0x10000),
# WRITE_DAC (0x40000), WRITE_OWNER (0x80000), GENERIC_WRITE (0x40000000), GENERIC_ALL (0x10000000).
# Same set as ENTRY_WRITE_MASK in crates/canvas-svc/src/secure.rs.
$script:InstallDirEntryWriteMask = 0x2 -bor 0x4 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x40000000 -bor 0x10000000
# Control over a PARENT folder: FILE_DELETE_CHILD (0x40), WRITE_DAC (0x40000), WRITE_OWNER (0x80000), GENERIC_ALL.
# A plain Modify ACE has none of these, so the bits are read, not the ACE name. DELETE (0x10000) is added for
# every parent except the drive root: with DELETE on a parent (Modify includes it) a user can rename that
# parent away and rebuild the install path with their own files in it. A drive root cannot be renamed.
$script:InstallDirParentControlMask = 0x40 -bor 0x40000 -bor 0x80000 -bor 0x10000000
$script:InstallDirParentDeleteBit = 0x10000
$script:TrustedInstallerSid = 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'

# Who may hold write access or own a PARENT folder. Windows owns C:\ and C:\Program Files as TrustedInstaller.
function Test-InstallDirParentSidTrusted {
    param([string]$Sid)
    return ((Test-OwnerSidAllowed -Sid $Sid) -or $Sid -eq $script:TrustedInstallerSid)
}

# The first ACE (allow, not inherit-only) that gives a principal other than SYSTEM, Administrators or
# TrustedInstaller a right in $Mask. Returns the SID, or $null.
function Find-UntrustedAceSid {
    param($Aces, [int]$Mask)
    foreach ($a in @($Aces)) {
        if (-not $a.Allow -or $a.InheritOnly) { continue }
        if (([int]$a.Mask -band $Mask) -eq 0) { continue }
        if (-not (Test-InstallDirParentSidTrusted -Sid $a.Sid)) { return $a.Sid }
    }
    return $null
}

# What is on disk. Nothing here follows a junction: the caller checks IsReparse first.
# Aces reads the raw descriptor, so a NULL DACL (everyone, everything) and an ACE type this check cannot
# parse (object, compound, callback) are both seen, and both count as granting (fail closed, like the
# Rust check in crates/canvas-svc/src/secure.rs).
function New-InstallDirReader {
    return @{
        Exists    = { param($p) $null -ne (Get-PathAttributesIfThere -Path $p) }
        IsDir     = { param($p) [bool]([System.IO.File]::GetAttributes($p) -band [System.IO.FileAttributes]::Directory) }
        IsReparse = { param($p) [bool]([System.IO.File]::GetAttributes($p) -band [System.IO.FileAttributes]::ReparsePoint) }
        List      = { param($p) [System.IO.Directory]::GetFileSystemEntries($p) }
        OwnerSid  = { param($p) Get-PathOwnerSid -Path $p }
        Aces      = {
            param($p)
            $acl = Get-Acl -LiteralPath $p
            $raw = New-Object System.Security.AccessControl.RawSecurityDescriptor($acl.GetSecurityDescriptorBinaryForm(), 0)
            $dacl = $raw.DiscretionaryAcl
            if ($null -eq $dacl) {
                return @([pscustomobject]@{ Sid = 'S-1-1-0'; Mask = 0x1f01ff; Allow = $true; InheritOnly = $false })
            }
            # Deny, audit, alarm and label families grant nothing (same list as ace_type_grants_nothing in Rust).
            $grantsNothing = 1, 2, 3, 6, 7, 8, 10, 12, 13, 14, 15, 16, 17, 18, 19
            foreach ($ace in $dacl) {
                $type = [int]$ace.AceType
                $inheritOnly = [bool](([int]$ace.AceFlags) -band 0x08)
                if ($type -eq 0) {
                    [pscustomobject]@{ Sid = $ace.SecurityIdentifier.Value; Mask = [int]$ace.AccessMask; Allow = $true; InheritOnly = $inheritOnly }
                } elseif ($grantsNothing -contains $type) {
                    [pscustomobject]@{ Sid = ''; Mask = 0; Allow = $false; InheritOnly = $inheritOnly }
                } else {
                    [pscustomobject]@{ Sid = "unparsed-ace-type-$type"; Mask = 0x1f01ff; Allow = $true; InheritOnly = $inheritOnly }
                }
            }
        }
    }
}

# What changes disk. Create makes the folder already protected (no window with the inherited ACL).
# Lock replaces ONLY the DACL, protected: the owner is never changed, so a folder somebody else owns
# is still seen as theirs afterwards and refused, never adopted.
function New-InstallDirApplier {
    return @{
        Create = {
            param($p)
            $sec = New-Object System.Security.AccessControl.DirectorySecurity
            $sec.SetSecurityDescriptorSddlForm($script:CanvasConst.MachineHomeSddl, [System.Security.AccessControl.AccessControlSections]::Access)
            [System.IO.Directory]::CreateDirectory($p, $sec) | Out-Null
        }
        Lock = {
            param($p)
            $sec = New-Object System.Security.AccessControl.DirectorySecurity
            $sec.SetSecurityDescriptorSddlForm($script:CanvasConst.MachineHomeSddl, [System.Security.AccessControl.AccessControlSections]::Access)
            Set-Acl -LiteralPath $p -AclObject $sec -ErrorAction Stop
        }
    }
}

# Every folder above $Path up to the drive root. Folders that do not exist yet are skipped. Returns $null
# when all pass, else the reason.
function Find-InstallDirParentProblem {
    param([string]$Path, [hashtable]$Reader)
    $parent = [System.IO.Path]::GetDirectoryName($Path)
    while ($parent) {
        if (& $Reader.Exists $parent) {
            $isRoot = -not [System.IO.Path]::GetDirectoryName($parent)
            if ((-not $isRoot) -and (& $Reader.IsReparse $parent)) {
                return "'$parent', a folder above it, is a junction or symbolic link"
            }
            $owner = & $Reader.OwnerSid $parent
            if (-not (Test-InstallDirParentSidTrusted -Sid $owner)) {
                return "'$parent', a folder above it, is owned by $owner, not SYSTEM, Administrators or TrustedInstaller"
            }
            $mask = $script:InstallDirParentControlMask
            if (-not $isRoot) { $mask = $mask -bor $script:InstallDirParentDeleteBit }
            $who = Find-UntrustedAceSid -Aces (& $Reader.Aces $parent) -Mask $mask
            if ($who) {
                return "'$parent', a folder above it, lets $who change its permissions, rename it or delete what is in it"
            }
        }
        $parent = [System.IO.Path]::GetDirectoryName($parent)
    }
    return $null
}

# Every entry under $Root, root included (a junction is never entered): no junction or symlink, owned by
# SYSTEM or Administrators, and no one else can write it. Returns $null when all pass, else the reason.
function Find-InstallDirTreeProblem {
    param([string]$Root, [hashtable]$Reader)
    $stack = New-Object System.Collections.Generic.Stack[string]
    $stack.Push($Root)
    while ($stack.Count -gt 0) {
        $p = $stack.Pop()
        if (& $Reader.IsReparse $p) { return "'$p' is a junction or symbolic link" }
        $owner = & $Reader.OwnerSid $p
        if (-not (Test-OwnerSidAllowed -Sid $owner)) { return "'$p' is owned by $owner, not SYSTEM or Administrators" }
        $who = Find-UntrustedAceSid -Aces (& $Reader.Aces $p) -Mask $script:InstallDirEntryWriteMask
        if ($who) { return "'$p' can be changed by $who" }
        if (& $Reader.IsDir $p) {
            foreach ($child in @(& $Reader.List $p)) { $stack.Push($child) }
        }
    }
    return $null
}

# The one install-folder guard, for setup and uninstall.
#   -Mode Install  1. read-only checks FIRST: every parent (junction, owner, rights), then the folder and
#                     every entry in it. A refusal here has changed nothing.
#                  2. a folder that does not exist yet is created WITH the protected descriptor in one call (its
#                     parents were walked before this); a junction or foreign owner found there is refused.
#                  3. an existing folder is locked (protected ACL); a new one was born protected and is not
#                     locked again. Then the folder, its entries and its parents are checked again.
#   -Mode Verify   (uninstall) the read-only checks only: no create and no lock; a missing folder passes.
# Throws a plain "STOP:" message at the first problem. Never deletes or adopts anything.
function Assert-InstallDirProtected {
    param(
        [Parameter(Mandatory)][string]$Path,
        [ValidateSet('Install', 'Verify')][string]$Mode = 'Install',
        [hashtable]$Reader = (New-InstallDirReader),
        [hashtable]$Applier = (New-InstallDirApplier),
        [string]$LogFile
    )
    $locked = $false
    $created = $false
    $verb = if ($Mode -eq 'Install') { 'install into' } else { 'run from' }
    $stop = {
        param($why)
        $tail = if ($Mode -eq 'Install') {
            $state = if ($locked) { 'Setup locked this folder to administrators only before it found this.' }
                     elseif ($created) { 'Setup asked for this folder to be created already protected, and changed nothing else.' }
                     else { 'The folder''s permissions were not changed.' }
            "Nothing was copied. $state Setup never deletes or takes over your files. Choose another folder, under Program Files (the default) or directly under a drive (such as D:\canvas-rgb), or remove this one yourself, then run setup again."
        } else {
            'Nothing was removed or run. Install canvas-rgb again into the default folder under Program Files, then remove this old folder by hand.'
        }
        "STOP: canvas-rgb will not $verb '$Path': $why. canvas-rgb runs programs from its folder as the system, so only administrators may be able to change it. $tail"
    }
    if ($Path -notmatch '^[A-Za-z]:\\') { throw (& $stop 'it is not a full drive path') }
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
    if ($full -match '^[A-Za-z]:$') { throw (& $stop 'it is a whole drive') }

    $exists = [bool](& $Reader.Exists $full)
    if (-not $exists -and $Mode -eq 'Verify') { return }
    # Setup creates only the last folder. A missing folder above it would be created with the
    # permissions it inherits (often ones that let any user rename it), refused afterwards and left
    # behind, so it is refused before anything is made.
    $above = [System.IO.Path]::GetDirectoryName($full)
    if (-not $exists -and $above -and -not (& $Reader.Exists $above)) {
        throw (& $stop "the folder above it, '$above', does not exist")
    }

    # 1. Read-only, before anything is changed. The parents come first: with them safe, a user can neither
    #    rename nor delete the folder or a parent, so the folder cannot be swapped for a junction
    #    between these checks and the lock.
    $problem = Find-InstallDirParentProblem -Path $full -Reader $Reader
    if ($problem) { throw (& $stop $problem) }
    if ($exists) {
        if (-not (& $Reader.IsDir $full)) { throw (& $stop 'it is a file, not a folder') }
        $problem = Find-InstallDirTreeProblem -Root $full -Reader $Reader
        if ($problem) { throw (& $stop $problem) }
    }
    if ($Mode -eq 'Verify') { return }

    # 2. A new folder is created WITH the protected descriptor in the one call and is never locked
    #    separately: if something (a junction) was put at the path after the read above, Create does
    #    nothing, and a separate lock would follow that junction and re-permission its target. So the
    #    created path is looked at first, and a junction or a foreign owner is refused with nothing locked.
    if (-not $exists) {
        try { & $Applier.Create $full } catch { throw (& $stop "the folder could not be created ($($_.Exception.Message))") }
        $created = $true
        if (& $Reader.IsReparse $full) { throw (& $stop "'$full' is a junction or symbolic link that appeared before the folder could be created") }
        $owner = & $Reader.OwnerSid $full
        if (-not (Test-OwnerSidAllowed -Sid $owner)) { throw (& $stop "'$full' is owned by $owner, not SYSTEM or Administrators") }
    } else {
        # 3. An existing folder that the checks above found admin-owned and junction-free is locked.
        try { & $Applier.Lock $full } catch { throw (& $stop "its permissions could not be locked ($($_.Exception.Message))") }
        $locked = $true
    }
    $problem = Find-InstallDirTreeProblem -Root $full -Reader $Reader
    if ($problem) { throw (& $stop $problem) }
    $problem = Find-InstallDirParentProblem -Path $full -Reader $Reader
    if ($problem) { throw (& $stop $problem) }
}

# Keeps the install-folder check where the uninstaller can trust it: a "check" folder in the protected
# machine home (SYSTEM and Administrators write, everyone else reads). The check is two files, the script
# and lib.ps1 it dot-sources. An existing folder or file that is a junction or owned by a non-admin is
# refused, never replaced.
function Copy-InstallDirCheck {
    param([Parameter(Mandatory)][string]$SourceDir, [Parameter(Mandatory)][string]$MachineHome)
    $dest = Join-Path $MachineHome 'check'
    foreach ($p in @($dest) + @('check-install-dir.ps1', 'lib.ps1' | ForEach-Object { Join-Path $dest $_ })) {
        if ($null -eq (Get-PathAttributesIfThere -Path $p)) { continue }
        if ((Get-Item -LiteralPath $p -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
            throw "STOP: '$p' is a junction or symbolic link. Setup never follows or deletes it. Check it yourself and remove it, then run setup again."
        }
        $sid = Get-PathOwnerSid -Path $p
        if (-not (Test-OwnerSidAllowed -Sid $sid)) {
            throw "STOP: '$p' is owned by $sid, not SYSTEM or Administrators. Setup never deletes or takes over an existing file. Check it yourself and remove it, then run setup again."
        }
    }
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    foreach ($f in 'check-install-dir.ps1', 'lib.ps1') {
        Copy-Item -LiteralPath (Join-Path $SourceDir $f) -Destination (Join-Path $dest $f) -Force
    }
}
