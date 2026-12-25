$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# Round 4 hardening: elevated code must not follow user-planted junctions, and must only run the official PawnIO
# installer from a protected copy. Temp folders and junctions made with mklink /J only; nothing real is touched.
$instDir = Join-Path $PSScriptRoot '..'
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("canvas-rgb-hard-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null

function New-Junction([string]$Link, [string]$Target) {
    $o = & cmd.exe /c "mklink /J `"$Link`" `"$Target`"" 2>&1
    if (-not (Test-Path -LiteralPath $Link)) { throw "mklink failed: $o" }
}
function New-Tree([string]$Root) {
    New-Item -ItemType Directory -Path (Join-Path $Root 'a\b') -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $Root 'top.txt'), 't')
    [System.IO.File]::WriteAllText((Join-Path $Root 'a\mid.txt'), 'm')
    $ro = Join-Path $Root 'a\b\ro.txt'
    [System.IO.File]::WriteAllText($ro, 'r'); [System.IO.File]::SetAttributes($ro, 'ReadOnly')
}

try {
    # ---- findings 1 and 2: junction handling
    $victim = Join-Path $tmp 'victim'; New-Item -ItemType Directory -Path $victim | Out-Null
    $canary = Join-Path $victim 'canary.txt'; [System.IO.File]::WriteAllText($canary, 'precious')

    Test-Case 'chain: plain folders have no reparse point' {
        $t = Join-Path $tmp 'plain'; New-Tree $t
        Assert-True ($null -eq (Get-ReparseInChain -Path (Join-Path $t 'a\mid.txt'))) 'should be null'
    }
    Test-Case 'chain: a junction is found on the path itself and above it' {
        $j = Join-Path $tmp 'j1'; New-Junction $j $victim
        Assert-Equal (Get-ReparseInChain -Path $j) $j
        Assert-Equal (Get-ReparseInChain -Path (Join-Path $j 'canary.txt')) $j
    }
    Test-Case 'find: reports a junction inside a tree and does not walk into it' {
        $t = Join-Path $tmp 'withj'; New-Tree $t
        $j = Join-Path $t 'a\b\link'; New-Junction $j $victim
        $f = @(Find-ReparseEntries -Root $t)
        Assert-Equal $f.Count 1
        Assert-Equal $f[0] $j
    }
    Test-Case 'purge: a plain tree (read-only file included) is deleted completely' {
        $t = Join-Path $tmp 'purge-ok'; New-Tree $t
        Remove-UserTreeNoFollow -Root $t
        Assert-True (-not (Test-Path -LiteralPath $t)) 'tree should be gone'
    }
    Test-Case 'purge: a junction inside the tree makes it refuse, delete nothing, and leave the target alone' {
        $t = Join-Path $tmp 'purge-j'; New-Tree $t
        New-Junction (Join-Path $t 'a\link') $victim
        Assert-Throws { Remove-UserTreeNoFollow -Root $t } 'junction or symbolic link'
        Assert-True (Test-Path -LiteralPath (Join-Path $t 'top.txt')) 'nothing may be deleted before the refusal'
        Assert-True (Test-Path -LiteralPath (Join-Path $t 'a\b\ro.txt')) 'deep file kept'
        Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
    }
    Test-Case 'purge: the root itself being a junction is refused and the target survives' {
        $j = Join-Path $tmp 'rootj'; New-Junction $j $victim
        Assert-Throws { Remove-UserTreeNoFollow -Root $j } 'junction or symbolic link'
        Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
    }
    Test-Case 'purge: a parent folder that is a junction is refused too' {
        $real = Join-Path $tmp 'real-parent'; New-Item -ItemType Directory -Path $real | Out-Null
        New-Tree (Join-Path $real 'canvas-rgb')
        $j = Join-Path $tmp 'parentj'; New-Junction $j $real
        Assert-Throws { Remove-UserTreeNoFollow -Root (Join-Path $j 'canvas-rgb') } 'junction or symbolic link'
        Assert-True (Test-Path -LiteralPath (Join-Path $real 'canvas-rgb\top.txt')) 'files behind the junction survive'
    }

    Test-Case 'purge: a folder swapped for a junction while deleting is refused at the opened handle and the target survives' {
        $t = Join-Path $tmp 'purge-swap'; New-Tree $t
        $swapDir = Join-Path $t 'a\b'
        $script:SwapDone6 = $false
        $hook = {
            param($p)
            if (-not $script:SwapDone6 -and $p -eq $swapDir) {
                $script:SwapDone6 = $true
                Remove-Item -LiteralPath $swapDir -Recurse -Force
                New-Junction $swapDir $victim
            }
        }
        Assert-Throws { Remove-UserTreeNoFollow -Root $t -BeforeEntry $hook } 'junction or symbolic link'
        Assert-True $script:SwapDone6 'the hook really swapped the folder at the worst moment'
        Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
        Assert-True (Test-Path -LiteralPath $canary) 'the canary outside the tree is untouched'
    }
    Test-Case 'purge: a file swapped for a junction while deleting is refused and the target survives' {
        $t = Join-Path $tmp 'purge-swap-file'; New-Tree $t
        $swapFile = Join-Path $t 'a\mid.txt'
        $script:SwapDone6 = $false
        $hook = {
            param($p)
            if (-not $script:SwapDone6 -and $p -eq $swapFile) {
                $script:SwapDone6 = $true
                Remove-Item -LiteralPath $swapFile -Force
                New-Junction $swapFile $victim
            }
        }
        Assert-Throws { Remove-UserTreeNoFollow -Root $t -BeforeEntry $hook } 'junction or symbolic link'
        Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
    }
    Test-Case 'purge: the folder above the tree swapped for a junction just before it starts is refused' {
        $above = Join-Path $tmp 'purge-above'; $t = Join-Path $above 'canvas-rgb'
        New-Item -ItemType Directory -Path $above -Force | Out-Null; New-Tree $t
        $other = Join-Path $tmp 'purge-other'; $theirs = Join-Path $other 'canvas-rgb'
        New-Item -ItemType Directory -Path $other -Force | Out-Null; New-Tree $theirs
        $before = @(Get-ChildItem -LiteralPath $theirs -Recurse -Force).Count
        $script:SwapDone6 = $false
        $hook = {
            param($p)
            if (-not $script:SwapDone6) {
                $script:SwapDone6 = $true
                Rename-Item -LiteralPath $above -NewName 'purge-above-moved'
                New-Junction $above $other
            }
        }
        Assert-Throws { Remove-UserTreeNoFollow -Root $t -BeforeEntry $hook } 'junction or symbolic link'
        Assert-True $script:SwapDone6 'the hook swapped the folder above'
        Assert-Equal @(Get-ChildItem -LiteralPath $theirs -Recurse -Force).Count $before
    }
    Test-Case 'purge: a short (8.3) name of the folder still deletes it' {
        $t = Join-Path $tmp 'purge short name'; New-Tree $t
        $short = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($t).ShortPath
        Remove-UserTreeNoFollow -Root $short
        Assert-True (-not (Test-Path -LiteralPath $t)) "still there (short name: $short)"
    }
    Test-Case 'purge: a tree deeper than a plain path (over 260 characters) is deleted completely' {
        $t = Join-Path $tmp 'purge-long'
        $seg = 'a' * 40
        $deep = $t
        foreach ($i in 1..7) { $deep = Join-Path $deep $seg }
        New-Item -ItemType Directory -Path ('\\?\' + $deep) -Force | Out-Null
        [System.IO.File]::WriteAllText(('\\?\' + $deep + '\deep.txt'), 'd')
        Assert-True ($deep.Length -gt 260) "the path really is long ($($deep.Length))"
        Remove-UserTreeNoFollow -Root $t
        Assert-True (-not (Test-Path -LiteralPath $t)) 'long tree should be gone'
    }
    Test-Case 'purge: a file another program has open, sharing deletes (a scanner, the indexer), does not stop it' {
        foreach ($share in 'ReadWrite, Delete', 'Read, Delete', 'Delete') {
            $t = Join-Path $tmp 'purge-shared'; New-Tree $t
            $fs = [System.IO.File]::Open((Join-Path $t 'a\mid.txt'), 'Open', 'Read', $share)
            try {
                Remove-UserTreeNoFollow -Root $t
                Assert-True (-not (Test-Path -LiteralPath $t)) "the tree is gone while the file is still open ($share)"
            } finally { $fs.Dispose() }
        }
    }
    Test-Case 'purge: the folder above swapped for a symbolic link to this PC through its own share is refused' {
        $above = Join-Path $tmp 'purge-unc'; $t = Join-Path $above 'canvas-rgb'
        New-Item -ItemType Directory -Path $above -Force | Out-Null; New-Tree $t
        $other = Join-Path $tmp 'purge-unc-other'; $theirs = Join-Path $other 'canvas-rgb'
        New-Item -ItemType Directory -Path $other -Force | Out-Null; New-Tree $theirs
        $unc = '\\localhost\' + $other.Substring(0, 1) + '$' + $other.Substring(2)
        $probe = Join-Path $tmp 'unc-probe'
        & cmd.exe /c "mklink /D `"$probe`" `"$unc`"" 2>&1 | Out-Null
        if (-not (Test-Path -LiteralPath (Join-Path $probe 'canvas-rgb\top.txt'))) { Skip-Case 'purge: symbolic link to a share' 'no right to make symbolic links, or the drive share is closed'; return }
        [System.IO.Directory]::Delete($probe, $false)
        $before = @(Get-ChildItem -LiteralPath $theirs -Recurse -Force).Count
        # The tree by its own path and by the share, the link to the share and to the folder itself.
        $viaShare = '\\localhost\' + $t.Substring(0, 1) + '$' + $t.Substring(2)
        $moved = Join-Path $tmp 'purge-unc-moved'
        foreach ($case in @($t, $unc), @($viaShare, $unc), @($viaShare, $other)) {
            $script:SwapDone6 = $false
            $hook = {
                param($p)
                if (-not $script:SwapDone6) {
                    $script:SwapDone6 = $true
                    Rename-Item -LiteralPath $above -NewName 'purge-unc-moved'
                    if ($case[1] -eq $unc) { & cmd.exe /c "mklink /D `"$above`" `"$unc`"" 2>&1 | Out-Null } else { New-Junction $above $other }
                }
            }
            try {
                # A share may refuse to follow the link by itself ("could not be opened"); either way nothing is deleted.
                Assert-Throws { Remove-UserTreeNoFollow -Root $case[0] -BeforeEntry $hook } 'junction or symbolic link|could not be opened'
                Assert-True $script:SwapDone6 'the hook swapped the folder above'
                Assert-Equal @(Get-ChildItem -LiteralPath $theirs -Recurse -Force).Count $before "tree $($case[0]), link to $($case[1])"
            } finally {
                if ([System.IO.File]::GetAttributes($above) -band 0x400) { [System.IO.Directory]::Delete($above, $false) }
                if (Test-Path -LiteralPath $moved) { Rename-Item -LiteralPath $moved -NewName 'purge-unc' }
            }
        }
    }
    Test-Case 'purge: a tree on a share is deleted, and a folder in it swapped for a link is refused' {
        $t = Join-Path $tmp 'purge-share'; New-Tree $t
        $unc = '\\localhost\' + $t.Substring(0, 1) + '$' + $t.Substring(2)
        if (-not (Test-Path -LiteralPath (Join-Path $unc 'top.txt'))) { Skip-Case 'purge: tree on a share' 'the drive share is closed'; return }
        Remove-UserTreeNoFollow -Root $unc
        Assert-True (-not (Test-Path -LiteralPath $t)) 'the tree on the share is gone'
        New-Tree $t
        $swapDir = Join-Path $t 'a'
        $script:SwapDone6 = $false
        $hook = {
            param($p)
            if (-not $script:SwapDone6 -and $p.EndsWith('\a')) {
                $script:SwapDone6 = $true
                Rename-Item -LiteralPath $swapDir -NewName 'a-moved'
                New-Junction $swapDir $victim
            }
        }
        Assert-Throws { Remove-UserTreeNoFollow -Root $unc -BeforeEntry $hook } 'junction or symbolic link'
        Assert-Equal ([System.IO.File]::ReadAllText($canary)) 'precious'
    }
    Test-Case 'purge: a tree reached through a substituted drive letter is deleted' {
        $letter = @('R', 'Q', 'P', 'O', 'N', 'M' | Where-Object { -not (Test-Path -LiteralPath "${_}:\") })[0]
        if (-not $letter) { Skip-Case 'purge: substituted drive' 'no free drive letter'; return }
        $base = Join-Path $tmp 'purge-subst'; New-Tree (Join-Path $base 'canvas-rgb')
        & subst.exe "${letter}:" $base
        try {
            Remove-UserTreeNoFollow -Root "${letter}:\canvas-rgb"
            Assert-True (-not (Test-Path -LiteralPath (Join-Path $base 'canvas-rgb'))) 'the tree is gone'
        } finally { & subst.exe "${letter}:" /D }
    }
    Test-Case 'purge: a file held open by someone else stops the delete and is left in place' {
        $t = Join-Path $tmp 'purge-inuse'; New-Tree $t
        $held = Join-Path $t 'a\mid.txt'
        $fs = [System.IO.File]::Open($held, 'Open', 'Read', 'None')
        try {
            Assert-Throws { Remove-UserTreeNoFollow -Root $t } '.'
            Assert-True (Test-Path -LiteralPath $held) 'the held file is still there'
        } finally { $fs.Dispose() }
    }

    $startup = Join-Path $tmp 'Startup'; $bdir = Join-Path $tmp 'appdata\canvas-rgb\signalrgb-startup-backup'
    New-Item -ItemType Directory -Path $startup, $bdir -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $bdir 'SignalRgb.lnk'), 'lnk')
    $orig = Join-Path $startup 'SignalRgb.lnk'
    $ok = { param($o, $b) Test-StartupRestoreEntry -OriginalPath $o -BackupPath $b -StartupDir $startup -BackupDir $bdir }
    Test-Case 'restore entry: the exact pair setup writes is accepted' {
        $r = & $ok $orig (Join-Path $bdir 'SignalRgb.lnk')
        Assert-True $r.Ok $r.Reason
    }
    Test-Case 'restore entry: a destination outside the Startup folder is refused (including ..)' {
        Assert-True (-not (& $ok (Join-Path $tmp 'evil\SignalRgb.lnk') (Join-Path $bdir 'SignalRgb.lnk')).Ok)
        Assert-True (-not (& $ok (Join-Path $startup '..\evil\SignalRgb.lnk') (Join-Path $bdir 'SignalRgb.lnk')).Ok)
        Assert-True (-not (& $ok (Join-Path $startup 'sub\SignalRgb.lnk') (Join-Path $bdir 'SignalRgb.lnk')).Ok)
    }
    Test-Case 'restore entry: a source outside the backup folder is refused' {
        $other = Join-Path $tmp 'SignalRgb.lnk'; [System.IO.File]::WriteAllText($other, 'x')
        Assert-True (-not (& $ok $orig $other).Ok)
    }
    Test-Case 'restore entry: only .lnk files and matching names' {
        [System.IO.File]::WriteAllText((Join-Path $bdir 'x.exe'), 'x')
        Assert-True (-not (& $ok (Join-Path $startup 'x.exe') (Join-Path $bdir 'x.exe')).Ok)
        [System.IO.File]::WriteAllText((Join-Path $bdir 'Other.lnk'), 'x')
        Assert-True (-not (& $ok $orig (Join-Path $bdir 'Other.lnk')).Ok)
    }
    Test-Case 'restore entry: relative paths and an existing destination are refused' {
        Assert-True (-not (& $ok 'SignalRgb.lnk' (Join-Path $bdir 'SignalRgb.lnk')).Ok)
        [System.IO.File]::WriteAllText($orig, 'already here')
        Assert-True (-not (& $ok $orig (Join-Path $bdir 'SignalRgb.lnk')).Ok)
        Remove-Item -LiteralPath $orig -Force
    }
    Test-Case 'restore entry: a junction as the Startup folder or the backup folder is refused' {
        $realS = Join-Path $tmp 'RealStartup'; New-Item -ItemType Directory -Path $realS | Out-Null
        $js = Join-Path $tmp 'StartupJ'; New-Junction $js $realS
        $r = Test-StartupRestoreEntry -OriginalPath (Join-Path $js 'SignalRgb.lnk') -BackupPath (Join-Path $bdir 'SignalRgb.lnk') -StartupDir $js -BackupDir $bdir
        Assert-True (-not $r.Ok) 'startup junction'
        $realB = Join-Path $tmp 'RealBackup'; New-Item -ItemType Directory -Path $realB | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $realB 'SignalRgb.lnk'), 'x')
        $jb = Join-Path $tmp 'BackupJ'; New-Junction $jb $realB
        $r2 = Test-StartupRestoreEntry -OriginalPath $orig -BackupPath (Join-Path $jb 'SignalRgb.lnk') -StartupDir $startup -BackupDir $jb
        Assert-True (-not $r2.Ok) 'backup junction'
    }
    Test-Case 'uninstall-user.ps1: validates before it moves, never uses Remove-Item -Recurse or Move-Item on user paths' {
        $src = Get-Content -LiteralPath (Join-Path $instDir 'uninstall-user.ps1') -Raw
        Assert-True ($src.IndexOf('Get-ReparseInChain') -lt $src.IndexOf('Read-RestoreFile')) 'chain check before the record is read'
        Assert-True ($src.IndexOf('Test-StartupRestoreEntry') -lt $src.IndexOf('[System.IO.File]::Move')) 'validate, then move'
        Assert-True ($src -cnotmatch '(?<![A-Za-z])Move-Item') 'no Move-Item'
        Assert-True ($src -notmatch 'Remove-Item[^\r\n]*-Recurse') 'no Remove-Item -Recurse'
        Assert-True ($src.Contains('Remove-UserTreeNoFollow')) 'purge goes through the no-follow remover'
    }
    Test-Case 'uninstall-user.ps1: a profile folder that cannot be read (its share is offline) does not stop the rest' {
        $src = Get-Content -LiteralPath (Join-Path $instDir 'uninstall-user.ps1') -Raw
        $from = $src.IndexOf('# This may run in the elevated uninstaller'); $to = $src.IndexOf('$failed = $false')
        Assert-True ($from -gt 0 -and $to -gt $from) 'the check is where this test looks for it'
        $check = [scriptblock]::Create($src.Substring($from, $to - $from).Replace('exit 1', "throw 'stopped'"))
        $appData = '\\canvas-rgb-no-such-host.invalid\share\canvas-rgb'
        Assert-Throws { Get-ReparseInChain -Path $appData } 'could not be read'
        . $check
        $appData = Join-Path $tmp 'j1'
        Assert-Throws { . $check } 'stopped'
    }

    # ---- finding 3: PawnIO signer pin and protected copy
    $pubOk = 'E=admin@namazso.eu, CN=namazso.eu, O=namazso, L=Debrecen, C=HU'
    Test-Case 'pawnio signer: the real publisher subject with a Valid signature is accepted' {
        Assert-True (Test-PawnIoSignature -Status 'Valid' -Subject $pubOk).Ok
    }
    Test-Case 'pawnio signer: any other signer is refused even when the signature is Valid' {
        foreach ($s in 'CN=Microsoft Corporation, O=Microsoft Corporation, C=US', 'CN=namazso.eu.evil.example, O=namazso, C=HU',
                       'CN=NAMAZSO.EU, O=namazso, C=HU', 'CN=namazso.eu, O=someone else, C=HU', 'CN=namazso.eu, O=namazso, C=US', '') {
            $r = Test-PawnIoSignature -Status 'Valid' -Subject $s
            Assert-True (-not $r.Ok) "should refuse [$s]"
        }
    }
    Test-Case 'pawnio signer: a signature that is not Valid is refused whatever the name' {
        foreach ($st in 'NotSigned', 'HashMismatch', 'UnknownError', 'NotTrusted') {
            Assert-True (-not (Test-PawnIoSignature -Status $st -Subject $pubOk).Ok) $st
        }
    }
    Test-Case 'pawnio signer: an unsigned file and a missing file are refused' {
        $f = Join-Path $tmp 'unsigned.exe'; [System.IO.File]::WriteAllText($f, 'MZ not a real exe')
        Assert-True (-not (Test-PawnIoInstallerFile -Path $f).Ok)
        Assert-True (-not (Test-PawnIoInstallerFile -Path (Join-Path $tmp 'nope.exe')).Ok)
    }
    Test-Case 'pawnio signer: a genuinely signed file from another publisher (Windows notepad) is refused' {
        $np = Join-Path $env:SystemRoot 'System32\notepad.exe'
        $sig = Get-AuthenticodeSignature -LiteralPath $np
        if ($sig.Status -ne 'Valid') { return }   # nothing to prove on a machine where notepad is not validly signed
        $r = Test-PawnIoInstallerFile -Path $np
        Assert-True (-not $r.Ok) 'a Valid signature from Microsoft must not pass'
        Assert-True ($r.Reason -match 'not by the PawnIO publisher') $r.Reason
    }
    Test-Case 'pawnio signer: the installed PawnIO files (same certificate as the official installer) pass the pin' {
        $u = 'C:\Program Files\PawnIO\uninstall.exe'
        if (-not (Test-Path -LiteralPath $u)) { return }   # PawnIO not installed here
        $r = Test-PawnIoInstallerFile -Path $u
        Assert-True $r.Ok $r.Reason
    }
    Test-Case 'pawnio copy: the staged copy is byte-identical, in its own new folder, and independent of the source' {
        $signed = 'C:\Program Files\PawnIO\uninstall.exe'   # signed by the PawnIO publisher
        if (-not (Test-Path -LiteralPath $signed)) { return }   # PawnIO not installed here
        $src = Join-Path $tmp 'PawnIO_setup.exe'; Copy-Item -LiteralPath $signed -Destination $src
        $orig = [System.IO.File]::ReadAllBytes($src)
        $root = Join-Path $tmp 'staging'; New-Item -ItemType Directory -Path $root -Force | Out-Null
        $c1 = Copy-PawnIoToStaging -Source $src -StagingRoot $root -NoAcl
        [System.IO.File]::WriteAllText($src, 'swapped after the copy')
        Assert-True ([System.Linq.Enumerable]::SequenceEqual([byte[]][System.IO.File]::ReadAllBytes($c1), [byte[]]$orig)) 'the copy keeps the original bytes'
        Assert-True ($c1.StartsWith($root + '\pawnio-')) 'under the staging root'
        Copy-Item -LiteralPath $signed -Destination $src -Force
        $c2 = Copy-PawnIoToStaging -Source $src -StagingRoot $root -NoAcl
        Assert-True ($c1 -ne $c2) 'each copy gets a fresh folder'
    }
    Test-Case 'pawnio copy: an unsigned or wrongly signed source is refused before anything is copied' {
        $root = Join-Path $tmp 'staging-refuse'; New-Item -ItemType Directory -Path $root -Force | Out-Null
        $src = Join-Path $tmp 'not-pawnio.exe'; [System.IO.File]::WriteAllText($src, 'secret admin-only bytes')
        $threw = $false; try { Copy-PawnIoToStaging -Source $src -StagingRoot $root -NoAcl | Out-Null } catch { $threw = $true }
        Assert-True $threw 'refused'
        Assert-Equal @(Get-ChildItem -LiteralPath $root -Force).Count 0
        $threw = $false; try { Copy-PawnIoToStaging -Source "$env:SystemRoot\System32\notepad.exe" -StagingRoot $root -NoAcl | Out-Null } catch { $threw = $true }
        Assert-True $threw 'a file signed by someone else is refused'
        Assert-Equal @(Get-ChildItem -LiteralPath $root -Force).Count 0
    }
    Test-Case 'pawnio copy: a source that is a link is refused' {
        $root = Join-Path $tmp 'staging-link'; New-Item -ItemType Directory -Path $root -Force | Out-Null
        $target = Join-Path $tmp 'link-target'; New-Item -ItemType Directory -Path $target -Force | Out-Null
        $link = Join-Path $tmp 'link-src'; cmd /c mklink /J "$link" "$target" | Out-Null
        $threw = $false; try { Copy-PawnIoToStaging -Source $link -StagingRoot $root -NoAcl | Out-Null } catch { $threw = $true }
        Assert-True $threw 'refused'
        Assert-Equal @(Get-ChildItem -LiteralPath $root -Force).Count 0
    }
    Test-Case 'pawnio copy: the staging folder ACL is SYSTEM and Administrators only, not inherited' {
        $sec = New-AdminOnlyDirectorySecurity
        Assert-True $sec.AreAccessRulesProtected 'inheritance off'
        $sids = @($sec.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier]) | ForEach-Object { $_.IdentityReference.Value } | Sort-Object)
        Assert-Equal ($sids -join ',') 'S-1-5-18,S-1-5-32-544'
    }
    Test-Case 'setup-elevated.ps1: copies to the protected folder, then checks, then runs the copy (never the original)' {
        $src = Get-Content -LiteralPath (Join-Path $instDir 'setup-elevated.ps1') -Raw
        $a = $src.IndexOf('Copy-PawnIoToStaging'); $b = $src.IndexOf('Test-PawnIoInstallerFile'); $c1 = $src.IndexOf('Start-Process @pa')
        Assert-True (($a -gt 0) -and ($a -lt $b) -and ($b -lt $c1)) "order $a $b $c1"
        Assert-True ($src.Contains('FilePath = $staged')) 'runs the copy'
        Assert-True ($src -notmatch 'FilePath = \$PawnIoInstaller') 'never the original'
        Assert-True ($src.Contains("Join-Path `$programData 'staging'")) 'staging is under the protected ProgramData folder'
        Assert-True ($src.IndexOf('Initialize-MachineHome') -lt $a) 'the protected folder exists before the copy'
        Assert-True ($src -notmatch 'Status -ne ''Valid''') 'the old any-valid-signature check is gone'
    }
    Test-Case 'preflight.ps1 uses the pinned check' {
        $src = Get-Content -LiteralPath (Join-Path $instDir 'preflight.ps1') -Raw
        Assert-True ($src.Contains('Test-PawnIoInstallerFile')) 'pinned'
        Assert-True ($src -notmatch 'Status -ne ''Valid''') 'no bare Valid check'
    }
}
finally {
    # Junctions first, so the recursive delete cannot follow them.
    foreach ($d in Get-ChildItem -LiteralPath $tmp -Recurse -Force -Directory -ErrorAction SilentlyContinue) {
        if ($d.Attributes -band [System.IO.FileAttributes]::ReparsePoint) { & cmd.exe /c "rmdir `"$($d.FullName)`"" | Out-Null }
    }
    Get-ChildItem -LiteralPath $tmp -Recurse -Force -File -ErrorAction SilentlyContinue | ForEach-Object { try { $_.IsReadOnly = $false } catch { } }
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Complete-Tests 'Hardening'
