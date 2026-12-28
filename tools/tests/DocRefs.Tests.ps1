param(
    [string]$RepoRoot = ''
)
$ErrorActionPreference = 'Stop'
. ([System.IO.Path]::Combine($PSScriptRoot, '..', '..', 'installer', 'tests', '_assert.ps1'))

# Docs drift: a doc keeps naming a file or a `tools/` script after the code renames or removes
# it, and nothing fails (#623). This suite reads every doc in scope and checks each
# repo-relative path it names, in backticks or in a markdown link, against `git ls-files`: a
# path counts when a tracked file has exactly that path, or when a tracked file sits under it
# (a folder). It needs no CLI and no build, so it runs on Linux and on Windows.
#
# `CLAUDE.md` is a local, gitignored agent file: when it is absent (CI, and a fresh worktree) the
# suite prints SKIP and never counts a pass.
#
# A reference this checker cannot classify as a path in this repository goes in
# `tools/tests/doc-refs-allow.txt`, one entry per line with its reason. That file stays short;
# an entry that starts resolving fails the suite so it can be removed.

$suite = 'tools/tests/DocRefs.Tests.ps1'
if (-not $RepoRoot) { $RepoRoot = (Resolve-Path ([System.IO.Path]::Combine($PSScriptRoot, '..', '..'))).Path }
$RepoRoot = $RepoRoot.TrimEnd('\', '/')
$allowPath = [System.IO.Path]::Combine($PSScriptRoot, 'doc-refs-allow.txt')

# ---- what a doc may name ----

# The docs in scope (#623): the root files that describe the project, every `docs/*.md` and
# `docs/bug-classes/*.md`, and
# every markdown file under `.agents/skills/` and `.claude/skills/`. CLAUDE.md joins them only when
# it exists.
function Get-InScopeDocs {
    param([string]$Root)
    $docs = New-Object System.Collections.ArrayList
    foreach ($name in @('README.md', 'CONTRIBUTING.md', 'AGENTS.md', 'CLAUDE.md')) {
        $p = [System.IO.Path]::Combine($Root, $name)
        if (Test-Path -LiteralPath $p -PathType Leaf) {
            [void]$docs.Add([pscustomobject]@{ File = $p; Label = $name })
        }
    }
    $docsDir = [System.IO.Path]::Combine($Root, 'docs')
    if (Test-Path -LiteralPath $docsDir -PathType Container) {
        foreach ($f in (Get-ChildItem -LiteralPath $docsDir -File -Filter '*.md' | Sort-Object Name)) {
            [void]$docs.Add([pscustomobject]@{ File = $f.FullName; Label = 'docs/' + $f.Name })
        }
    }
    # The bug classes, one file each (#694).
    $classDir = [System.IO.Path]::Combine($docsDir, 'bug-classes')
    if (Test-Path -LiteralPath $classDir -PathType Container) {
        foreach ($f in (Get-ChildItem -LiteralPath $classDir -File -Filter '*.md' | Sort-Object Name)) {
            [void]$docs.Add([pscustomobject]@{ File = $f.FullName; Label = 'docs/bug-classes/' + $f.Name })
        }
    }
    # Device protocol notes, one file each (#566).
    $protoDir = [System.IO.Path]::Combine($docsDir, 'protocols')
    if (Test-Path -LiteralPath $protoDir -PathType Container) {
        foreach ($f in (Get-ChildItem -LiteralPath $protoDir -File -Filter '*.md' | Sort-Object Name)) {
            [void]$docs.Add([pscustomobject]@{ File = $f.FullName; Label = 'docs/protocols/' + $f.Name })
        }
    }
    foreach ($skillsDir in @(
            [System.IO.Path]::Combine($Root, '.agents', 'skills'),
            [System.IO.Path]::Combine($Root, '.claude', 'skills'))) {
        if (Test-Path -LiteralPath $skillsDir -PathType Container) {
            foreach ($f in (Get-ChildItem -LiteralPath $skillsDir -Recurse -File -Filter '*.md' | Sort-Object FullName)) {
                $rel = $f.FullName.Substring($Root.Length).TrimStart('\', '/') -replace '\\', '/'
                [void]$docs.Add([pscustomobject]@{ File = $f.FullName; Label = $rel })
            }
        }
    }
    return @($docs)
}

# Every backticked span and every markdown link target on one line. Returns the raw text; the
# classification below decides whether it names a path at all.
# A span with spaces is a command or prose (`powershell -File tools/set-version.ps1 0.1.1`): each
# of its words is a reference too, so a script named inside a command is checked. Inside a fenced
# code block every word of the line is a reference. Words that start with no tracked top-level
# folder or file are dropped later, so flags, versions and prose never count.
function Get-LineReferences {
    param([string]$Line, [switch]$InFence)
    $refs = New-Object System.Collections.ArrayList
    $spans = New-Object System.Collections.ArrayList
    if ($InFence) { [void]$spans.Add($Line) }
    else {
        foreach ($m in [regex]::Matches($Line, '(`+)(.*?)\1')) {
            [void]$refs.Add($m.Groups[2].Value)
            if ($m.Groups[2].Value -match '\s') { [void]$spans.Add($m.Groups[2].Value) }
        }
        foreach ($m in [regex]::Matches($Line, '\]\(\s*([^)\s]+)')) { [void]$refs.Add($m.Groups[1].Value) }
    }
    foreach ($span in $spans) {
        foreach ($word in ($span -split '\s+')) {
            $w = $word.Trim("'", '"', '(', ')', '[', ']', ',', ';')
            if ($w) { [void]$refs.Add($w) }
        }
    }
    return @($refs)
}

# The path a reference names, or $null when it is not a repo-relative path: a URL or another
# scheme (https:, ws:, mailto:, C:), a machine path (%ProgramData%\..., C:\..., ~/...), a
# placeholder (X.Y.Z, <version>, <name>), a glob (*), a route (/api/...), a fragment of a path
# (src/views) or prose. A trailing `:line`, `:12-20` or `:1,2,9` is dropped: the suite checks
# the file, not the line number.
function Get-ReferencePath {
    param([string]$Raw)
    $t = $Raw.Trim()
    if (-not $t) { return $null }
    if ($t -match '^[A-Za-z][A-Za-z0-9+.-]*:') { return $null }
    if ($t -match '^[\\/~%<$*{@]') { return $null }
    if ($t -match '[\s<>${}*|="`]') { return $null }
    if ($t.Contains('...') -or $t.Contains([char]0x2192)) { return $null }
    $t = [regex]::Replace($t, '#.*$', '')
    $t = [regex]::Replace($t, ':\d+([-,]\d+)*$', '')
    $t = $t.TrimEnd('.', ',', ';', ':', ')', '/', '\')
    if (-not $t) { return $null }
    return $t
}

# Paths the build or a package manager writes; a doc may name them without them being tracked.
function Test-GeneratedPath {
    param([string]$Lower)
    foreach ($part in $Lower.Split('/')) {
        if ($part -eq '.build' -or $part -eq 'target' -or $part -eq 'node_modules' -or
            $part -eq '.next' -or $part -eq 'out') { return $true }
    }
    return $false
}

# The allowlist: one `reference | reason` per line. Comments start with `#`.
function Read-AllowList {
    param([string]$Path)
    $map = @{}
    $bad = New-Object System.Collections.ArrayList
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return [pscustomobject]@{ Map = $map; Bad = @($bad) }
    }
    $n = 0
    foreach ($line in [System.IO.File]::ReadAllLines($Path)) {
        $n++
        $t = $line.Trim()
        if (-not $t -or $t.StartsWith('#')) { continue }
        $at = $t.IndexOf('|')
        if ($at -lt 1) {
            [void]$bad.Add("$Path`:$n matches no 'reference | reason'")
            continue
        }
        $key = $t.Substring(0, $at).Trim().ToLowerInvariant()
        $reason = $t.Substring($at + 1).Trim()
        if (-not $key) { [void]$bad.Add("$Path`:$n has no reference"); continue }
        if (-not $reason) { [void]$bad.Add("$Path`:$n has no reason"); continue }
        if ($map.ContainsKey($key)) { [void]$bad.Add("$Path`:$n repeats $key"); continue }
        $map[$key] = $reason
    }
    return [pscustomobject]@{ Map = $map; Bad = @($bad) }
}

# The whole check, as a function so the fixtures can drive it: every path a doc names that is
# not a tracked file or folder is a problem, unless the allowlist names it with a reason.
function Get-DocRefProblems {
    param(
        [string]$Root,
        [string[]]$Index,
        [object[]]$Docs,
        [hashtable]$Allow
    )
    $fileSet = @{}
    $dirSet = @{}
    $rootDirs = @{}
    $rootFiles = @{}
    foreach ($p in $Index) {
        $key = $p.TrimEnd('/').ToLowerInvariant()
        if (-not $key) { continue }
        $fileSet[$key] = $true
        $parts = $key.Split('/')
        if ($parts.Length -eq 1) { $rootFiles[$key] = $true }
        else { $rootDirs[$parts[0]] = $true }
        for ($i = 1; $i -lt $parts.Length; $i++) {
            $dirSet[($parts[0..($i - 1)] -join '/')] = $true
        }
    }

    $problems = New-Object System.Collections.ArrayList
    $allowed = New-Object System.Collections.ArrayList
    $seen = @{}
    $checked = 0
    foreach ($doc in $Docs) {
        if (-not (Test-Path -LiteralPath $doc.File -PathType Leaf)) { throw "missing doc: $($doc.Label)" }
        $lines = [System.IO.File]::ReadAllLines($doc.File)
        $inFence = $false
        for ($n = 0; $n -lt $lines.Length; $n++) {
            if ($lines[$n] -match '^\s{0,3}(```|~~~)') { $inFence = -not $inFence; continue }
            foreach ($raw in (Get-LineReferences $lines[$n] -InFence:$inFence)) {
                $t = Get-ReferencePath $raw
                if (-not $t) { continue }
                $lower = $t.TrimEnd('/').ToLowerInvariant()
                $parts = $lower.Split('/')
                if ($parts.Length -eq 1) {
                    if (-not ($rootFiles.ContainsKey($lower) -or $rootDirs.ContainsKey($lower))) { continue }
                } else {
                    if (-not $rootDirs.ContainsKey($parts[0])) { continue }
                }
                if (Test-GeneratedPath $lower) { continue }
                $dedupe = "$($doc.Label)|$($n + 1)|$lower"
                if ($seen.ContainsKey($dedupe)) { continue }
                $seen[$dedupe] = $true
                $checked++
                if ($fileSet.ContainsKey($lower) -or $dirSet.ContainsKey($lower)) { continue }
                if ($Allow.ContainsKey($lower)) {
                    [void]$allowed.Add([pscustomobject]@{ Doc = $doc.Label; Line = $n + 1; Reference = $t; Reason = $Allow[$lower] })
                    continue
                }
                [void]$problems.Add([pscustomobject]@{ Doc = $doc.Label; Line = $n + 1; Reference = $t })
            }
        }
    }
    return [pscustomobject]@{ Problems = @($problems); Allowed = @($allowed); Checked = $checked }
}

function Format-Problems {
    param($Problems)
    return (@($Problems | ForEach-Object { "$($_.Doc):$($_.Line): $($_.Reference)" }) -join "`n  ")
}

# ---- the fixtures, driven through the same functions ----

$fixtureRoot = [System.IO.Path]::Combine($PSScriptRoot, 'fixtures', 'doc-refs')
$fixtureIndex = @('crates/real/src/lib.rs', 'docs/present.md', 'tools/present.ps1')
function Get-FixtureDoc([string]$Name) {
    return [pscustomobject]@{
        File = [System.IO.Path]::Combine($fixtureRoot, $Name)
        Label = 'tools/tests/fixtures/doc-refs/' + $Name
    }
}

# ---- 1. the real docs on this branch name only paths that exist ----

Test-Case 'every repo path the docs name exists' {
    $tracked = @(& git -C $RepoRoot ls-files)
    if ($LASTEXITCODE -ne 0 -or $tracked.Count -eq 0) { throw "git ls-files found nothing under $RepoRoot" }
    $docs = Get-InScopeDocs $RepoRoot
    if ($docs.Count -lt 8) { throw "only $($docs.Count) docs in scope; the scope is broken" }
    $allow = Read-AllowList $allowPath
    $result = Get-DocRefProblems -Root $RepoRoot -Index $tracked -Docs $docs -Allow $allow.Map
    Write-Host "checked  $($result.Checked) path reference(s) across $($docs.Count) doc(s); $($result.Allowed.Count) on the allowlist"
    if ($result.Checked -lt 50) { throw "only $($result.Checked) path references found; the extractor is broken" }
    if ($result.Problems.Count -gt 0) {
        throw ("$($result.Problems.Count) doc reference(s) name nothing that exists:`n  " + (Format-Problems $result.Problems))
    }
}

# ---- 2. a stale path and a stale tools/ script fail, naming doc:line and the reference ----

Test-Case 'a stale path and a stale tools/ script fail' {
    $result = Get-DocRefProblems -Root $fixtureRoot -Index $fixtureIndex -Docs @((Get-FixtureDoc 'stale-path.md')) -Allow @{}
    $text = Format-Problems $result.Problems
    if ($result.Problems.Count -lt 2) { throw "expected the fixture's stale path and script, got:`n  $text" }
    if ($text -notmatch 'stale-path\.md:\d+: crates/canvas-ghost/src/missing\.rs') { throw "the stale crate path did not fail:`n  $text" }
    if ($text -notmatch 'stale-path\.md:\d+: tools/ghost-check\.ps1') { throw "the stale tools/ script did not fail:`n  $text" }
    if ($text -notmatch 'stale-path\.md:\d+: tools/ghost-run\.ps1') { throw "a stale tools/ script inside a command span did not fail:`n  $text" }
    if ($text -notmatch 'stale-path\.md:\d+: tools/ghost-fenced\.ps1') { throw "a stale tools/ script in a fenced block did not fail:`n  $text" }
    Write-Host "FAIL as expected  $($result.Problems.Count) stale reference(s):"
    foreach ($line in ($text -split "`n")) { Write-Host "      $line" }
}

# ---- 3. the allowlist suppresses a reference, and only with a reason ----

Test-Case 'the allowlist suppresses a named reference' {
    $allow = @{ 'tools/ghost-check.ps1' = 'fixture: the script is named to show the allowlist works' }
    $result = Get-DocRefProblems -Root $fixtureRoot -Index $fixtureIndex -Docs @((Get-FixtureDoc 'stale-path.md')) -Allow $allow
    $text = Format-Problems $result.Problems
    if ($text -match 'ghost-check') { throw "the allowlisted reference still failed:`n  $text" }
    if ($text -notmatch 'canvas-ghost') { throw "the allowlist hid more than its own entry:`n  $text" }
    if ($result.Allowed.Count -ne 1) { throw "expected 1 allowed reference, got $($result.Allowed.Count)" }
}

Test-Case 'every allowlist entry still names a missing path and carries a reason' {
    $tracked = @(& git -C $RepoRoot ls-files)
    if ($LASTEXITCODE -ne 0 -or $tracked.Count -eq 0) { throw "git ls-files found nothing under $RepoRoot" }
    $allow = Read-AllowList $allowPath
    if ($allow.Bad.Count -gt 0) { throw ("bad allowlist lines:`n  " + ($allow.Bad -join "`n  ")) }
    $result = Get-DocRefProblems -Root $RepoRoot -Index $tracked -Docs (Get-InScopeDocs $RepoRoot) -Allow @{}
    $missing = @{}
    foreach ($p in $result.Problems) { $missing[$p.Reference.ToLowerInvariant()] = $true }
    if ($allow.Map.Count -eq 0) { throw 'the allowlist is empty; either the docs are clean or the file is missing' }
    $stale = New-Object System.Collections.ArrayList
    foreach ($key in $allow.Map.Keys) {
        if (-not $missing.ContainsKey($key)) {
            [void]$stale.Add("$key now exists (or is no longer named); remove its allowlist entry")
        }
    }
    if ($stale.Count -gt 0) { throw ("allowlist entries are no longer needed:`n  " + ($stale -join "`n  ")) }
    Write-Host "checked  $($allow.Map.Count) allowlist entries, each with a reason, each still missing"
}

# ---- 4. what is not a repo path is never judged ----

Test-Case 'placeholders, machine paths, URLs and generated paths are not judged' {
    $result = Get-DocRefProblems -Root $fixtureRoot -Index $fixtureIndex -Docs @((Get-FixtureDoc 'noise.md')) -Allow @{}
    if ($result.Problems.Count -gt 0) {
        throw ("false positives in the noise fixture:`n  " + (Format-Problems $result.Problems))
    }
    if ($result.Checked -lt 2) { throw "the noise fixture has no checked references, so the case proves nothing (checked $($result.Checked))" }
    Write-Host "checked  $($result.Checked) real path(s) in the noise fixture; the placeholders, machine paths, URLs and generated paths were skipped"
}

# ---- 5. every doc in docs/ is scanned, and CLAUDE.md is not counted when absent ----

Test-Case 'every markdown file under docs/ is in scope' {
    $labels = @(Get-InScopeDocs $RepoRoot | ForEach-Object { $_.Label })
    $tracked = @(& git -C $RepoRoot ls-files -- 'docs/*.md')
    if ($LASTEXITCODE -ne 0 -or $tracked.Count -eq 0) { throw "git ls-files found no docs under $RepoRoot" }
    $missed = @($tracked | Where-Object { $labels -notcontains $_ })
    if ($missed.Count -gt 0) { throw ("docs this suite never reads:`n  " + ($missed -join "`n  ")) }
    Write-Host "checked  $($tracked.Count) markdown files under docs/, all in scope"
}

Test-Case 'CLAUDE.md is checked when present and skipped when absent' {
    $p = [System.IO.Path]::Combine($RepoRoot, 'CLAUDE.md')
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) {
        Skip-Case 'CLAUDE.md names only paths that exist' 'CLAUDE.md is absent (it is gitignored); CI skips it too'
        return
    }
    $tracked = @(& git -C $RepoRoot ls-files)
    $allow = Read-AllowList $allowPath
    $result = Get-DocRefProblems -Root $RepoRoot -Index $tracked -Docs @([pscustomobject]@{ File = $p; Label = 'CLAUDE.md' }) -Allow $allow.Map
    if ($result.Problems.Count -gt 0) {
        throw ("CLAUDE.md names paths that do not exist:`n  " + (Format-Problems $result.Problems))
    }
    Write-Host "checked  CLAUDE.md ($($result.Checked) path reference(s))"
}

Complete-Tests -Suite $suite
