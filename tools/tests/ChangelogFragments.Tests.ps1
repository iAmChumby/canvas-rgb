$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# Tests for tools/changelog.ps1 (#694): the fragments in changelog.d/ are checked, printed, and folded
# into CHANGELOG.md at a release. Each case runs on its own temp folder, removed at the end.

$script = [System.IO.Path]::Combine($PSScriptRoot, '..', 'changelog.ps1')
$ps = if (Get-Command pwsh -ErrorAction SilentlyContinue) { 'pwsh' } else { 'powershell.exe' }
$utf8 = New-Object System.Text.UTF8Encoding($false)
$roots = @()

function New-Root {
    param([hashtable]$Fragments = @{}, [string]$Unreleased = '', [string]$Newline = "`n")
    $d = Join-Path ([System.IO.Path]::GetTempPath()) ('canvas-rgb-fragments-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path (Join-Path $d 'changelog.d') | Out-Null
    $script:roots += $d
    $text = @(
        '# Changelog', '', '## [Unreleased]', '', $Unreleased, '## [0.2.0] - 2026-11-02', '', '### Added', '', '- Released. (#2)', '',
        '## [0.1.0] - 2026-10-29', '', '- First.', '',
        '[Unreleased]: https://github.com/o/r/compare/v0.2.0...HEAD', '[0.2.0]: https://github.com/o/r/compare/v0.1.0...v0.2.0',
        '[0.1.0]: https://github.com/o/r/releases/tag/v0.1.0', ''
    ) -join $Newline
    [System.IO.File]::WriteAllText((Join-Path $d 'CHANGELOG.md'), $text, $utf8)
    [System.IO.File]::WriteAllText([System.IO.Path]::Combine($d, 'changelog.d', 'README.md'), "# How`n", $utf8)
    foreach ($k in $Fragments.Keys) { [System.IO.File]::WriteAllText([System.IO.Path]::Combine($d, 'changelog.d', $k), $Fragments[$k], $utf8) }
    return $d
}
function Invoke-Changelog {
    param([string]$Root, [string[]]$More)
    $ErrorActionPreference = 'Continue'
    $out = & $ps -NoProfile -File $script @More -Root $Root 2>&1 | Out-String
    return @{ Exit = $LASTEXITCODE; Out = $out -replace "`r`n", "`n" }
}
function Read-Log { param([string]$Root) return [System.IO.File]::ReadAllText((Join-Path $Root 'CHANGELOG.md')) }

try {
    Test-Case 'a release folds every fragment, updates the links and empties the folder' {
        $root = New-Root @{ '9.fixed.md' = "- A fix. (#9)`n"; '7.added.md' = "- One. (#7)`n- Two,`n  wrapped. (#7)`n"; 'a-slug.added.md' = '- Three. (#8)' }
        $r = Invoke-Changelog $root @('-Release', '0.3.0', '-Date', '2026-12-01')
        Assert-Equal $r.Exit 0 $r.Out
        $want = @(
            '# Changelog', '', '## [Unreleased]', '', '## [0.3.0] - 2026-12-01', '', '### Added', '', '- One. (#7)', '- Two,', '  wrapped. (#7)', '- Three. (#8)', '',
            '### Fixed', '', '- A fix. (#9)', '', '## [0.2.0] - 2026-11-02', '', '### Added', '', '- Released. (#2)', '',
            '## [0.1.0] - 2026-10-29', '', '- First.', '',
            '[Unreleased]: https://github.com/o/r/compare/v0.3.0...HEAD', '[0.3.0]: https://github.com/o/r/compare/v0.2.0...v0.3.0', '[0.2.0]: https://github.com/o/r/compare/v0.1.0...v0.2.0',
            '[0.1.0]: https://github.com/o/r/releases/tag/v0.1.0', ''
        ) -join "`n"
        Assert-Equal (Read-Log $root) $want 'the folded changelog'
        Assert-Equal ((Get-ChildItem -LiteralPath (Join-Path $root 'changelog.d')).Name -join ',') 'README.md' 'only the README is left'
    }
    Test-Case 'Windows line endings stay Windows line endings' {
        $root = New-Root @{ '9.fixed.md' = "- A fix. (#9)`r`n" } -Newline "`r`n"
        $r = Invoke-Changelog $root @('-Release', '0.3.0')
        Assert-Equal $r.Exit 0 $r.Out
        Assert-True (-not ((Read-Log $root) -match '(?<!\r)\n')) 'no bare LF'
        Assert-True ((Read-Log $root).Contains("[Unreleased]: https://github.com/o/r/compare/v0.3.0...HEAD`r`n[0.3.0]:")) 'the links are updated'
    }
    Test-Case 'the check names each bad fragment, and a release refuses them and changes nothing' {
        foreach ($bad in @(@{ N = '9.md'; T = '- A.' }, @{ N = '9.fix.md'; T = '- A.' }, @{ N = '9.fixed.md'; T = 'No dash.' }, @{ N = '9.fixed.md'; T = '' },
                @{ N = '9.fixed.md'; T = "- A.`n`n## [0.2.0]" })) {
            $root = New-Root @{ $bad.N = $bad.T }
            $before = Read-Log $root
            foreach ($mode in @(@('-Check'), @('-Print'), @('-Release', '0.3.0'))) {
                $r = Invoke-Changelog $root $mode
                Assert-Equal $r.Exit 1 "$($bad.N) $mode"
                Assert-True ($r.Out.Contains("changelog.d/$($bad.N)")) "names the file: $($r.Out)"
            }
            Assert-Equal (Read-Log $root) $before 'unchanged'
            Assert-True (Test-Path -LiteralPath ([System.IO.Path]::Combine($root, 'changelog.d', $bad.N))) 'the fragment is kept'
        }
    }
    Test-Case 'a fragment that is not UTF-8 is refused, never folded with a broken character' {
        $root = New-Root
        [System.IO.File]::WriteAllBytes([System.IO.Path]::Combine($root, 'changelog.d', '9.fixed.md'), [byte[]](0x2D, 0x20, 0x41, 0xE9, 0x42))
        $r = Invoke-Changelog $root @('-Check')
        Assert-Equal $r.Exit 1 $r.Out
        Assert-True ($r.Out.Contains('not UTF-8')) $r.Out
    }
    Test-Case 'a line written under Unreleased is refused and pointed at changelog.d' {
        $r = Invoke-Changelog (New-Root -Unreleased "### Fixed`n`n- By hand. (#3)`n") @('-Check')
        Assert-Equal $r.Exit 1 $r.Out
        Assert-True ($r.Out.Contains('changelog.d/README.md')) $r.Out
    }
    Test-Case 'no fragments: the check passes and a release changes nothing' {
        $root = New-Root
        $before = Read-Log $root
        Assert-Equal (Invoke-Changelog $root @('-Check')).Exit 0 'check'
        Assert-Equal (Invoke-Changelog $root @('-Release', '0.3.0')).Exit 0 'release'
        Assert-Equal (Read-Log $root) $before 'unchanged'
    }
    Test-Case 'a version that is already released is refused and the fragment kept' {
        $root = New-Root @{ '9.fixed.md' = '- A fix. (#9)' }
        Assert-True ((Invoke-Changelog $root @('-Release', '0.2.0')).Exit -ne 0) 'refused'
        Assert-True (Test-Path -LiteralPath ([System.IO.Path]::Combine($root, 'changelog.d', '9.fixed.md'))) 'kept'
    }
    Test-Case 'the real changelog folds, and the release notes script reads the new section' {
        $root = New-Root @{ '9.fixed.md' = '- A fix. (#9)' }
        Copy-Item -LiteralPath ([System.IO.Path]::Combine($PSScriptRoot, '..', '..', 'CHANGELOG.md')) -Destination (Join-Path $root 'CHANGELOG.md') -Force
        # A line under Unreleased is the -Check step's to report, not this test's.
        $log = [regex]::Replace((Read-Log $root), '(?s)(## \[Unreleased\]\r?\n).*?(?=\r?\n## \[)', '$1')
        [System.IO.File]::WriteAllText((Join-Path $root 'CHANGELOG.md'), $log, $utf8)
        $r = Invoke-Changelog $root @('-Release', '999.0.0')
        Assert-Equal $r.Exit 0 $r.Out
        [System.IO.File]::WriteAllText((Join-Path $root 'x.sig'), 'sig', $utf8)
        $json = Join-Path $root 'latest.json'
        $out = & $ps -NoProfile -File ([System.IO.Path]::Combine($PSScriptRoot, '..', 'make-update-manifest.ps1')) -Version 999.0.0 -SigFile (Join-Path $root 'x.sig') -ChangelogFile (Join-Path $root 'CHANGELOG.md') -OutFile $json 2>&1 | Out-String
        Assert-Equal $LASTEXITCODE 0 $out
        Assert-Equal ([System.IO.File]::ReadAllText($json) | ConvertFrom-Json).notes "### Fixed`n`n- A fix. (#9)" 'the notes'
    }
} finally {
    foreach ($r in $roots) { Remove-Item -LiteralPath $r -Recurse -Force -ErrorAction SilentlyContinue }
}

Complete-Tests -Suite 'tools/tests/ChangelogFragments.Tests.ps1'
