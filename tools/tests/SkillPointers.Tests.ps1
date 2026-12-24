param(
    [string]$RepoRoot = ''
)
$ErrorActionPreference = 'Stop'
. ([System.IO.Path]::Combine($PSScriptRoot, '..', '..', 'installer', 'tests', '_assert.ps1'))

# The skills have one source, `.agents/skills/<name>/`. Claude Code looks only in
# `.claude/skills/`, so each skill has a pointer there: the source's frontmatter (the tool needs
# it to list the skill) and one line naming the source. The frontmatter is the one duplicated
# text, so this suite fails when a pointer is not exactly what its source says it should be, or
# when anything else appears under `.claude/skills/`. It also holds the setting that makes Gemini
# CLI read AGENTS.md, which it does not do by default.

$suite = 'tools/tests/SkillPointers.Tests.ps1'
if (-not $RepoRoot) { $RepoRoot = (Resolve-Path ([System.IO.Path]::Combine($PSScriptRoot, '..', '..'))).Path }

function Read-Lf([string]$Path) {
    return [System.IO.File]::ReadAllText($Path).Replace("`r`n", "`n")
}

# The text a pointer must hold, built from its source.
function Get-ExpectedPointer([string]$Name, [string]$SourceText) {
    $m = [regex]::Match($SourceText, '\A---\n(?:(?!---\n)[^\n]*\n)+---\n')
    if (-not $m.Success) { throw ".agents/skills/$Name/SKILL.md has no frontmatter" }
    if ($m.Value -notmatch ('(?m)^name: ' + [regex]::Escape($Name) + '$')) {
        throw ".agents/skills/$Name/SKILL.md: the frontmatter name is not the folder name"
    }
    if ($m.Value -notmatch '(?m)^description: \S') { throw ".agents/skills/$Name/SKILL.md has no description" }
    return $m.Value + "`nRead ``.agents/skills/$Name/SKILL.md`` (from the repository root) and follow it. It is the whole skill.`n"
}

# One line per problem under a repository root, as a function so the drift case can drive it.
function Get-PointerProblems([string]$Root) {
    $bad = New-Object System.Collections.ArrayList
    $sourceDir = [System.IO.Path]::Combine($Root, '.agents', 'skills')
    $pointerDir = [System.IO.Path]::Combine($Root, '.claude', 'skills')
    $names = @(Get-ChildItem -LiteralPath $sourceDir -Directory | ForEach-Object { $_.Name })
    if ($names.Count -eq 0) { [void]$bad.Add('.agents/skills/ holds no skill') }
    foreach ($name in $names) {
        $pointer = [System.IO.Path]::Combine($pointerDir, $name, 'SKILL.md')
        if (-not (Test-Path -LiteralPath $pointer -PathType Leaf)) {
            [void]$bad.Add(".claude/skills/$name/SKILL.md is missing")
            continue
        }
        $expected = Get-ExpectedPointer $name (Read-Lf ([System.IO.Path]::Combine($sourceDir, $name, 'SKILL.md')))
        if ((Read-Lf $pointer) -cne $expected) {
            [void]$bad.Add(".claude/skills/$name/SKILL.md differs from its source; it must be:`n$expected")
        }
    }
    # -Name gives paths relative to the folder, which also holds when it is reached by a short (8.3) name.
    foreach ($f in (Get-ChildItem -LiteralPath $pointerDir -Recurse -File -Force -Name)) {
        $rel = $f -replace '\\', '/'
        if (@($names | ForEach-Object { "$_/SKILL.md" }) -cnotcontains $rel) {
            [void]$bad.Add(".claude/skills/$rel is not a pointer; put the file in .agents/skills/")
        }
    }
    return @($bad)
}

Test-Case 'every skill has a pointer that matches its source' {
    $bad = @(Get-PointerProblems $RepoRoot)
    if ($bad.Count -gt 0) { throw ($bad -join "`n  ") }
}

Test-Case 'a drifted, missing or extra pointer fails' {
    # Not New-TestDir: it needs $env:TEMP, which a Linux runner does not set.
    $dir = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), 'skill-pointers-' + [guid]::NewGuid().ToString('N'))
    try {
        $front = "---`nname: demo`ndescription: One.`n---`n"
        $source = [System.IO.Path]::Combine($dir, '.agents', 'skills', 'demo')
        $pointer = [System.IO.Path]::Combine($dir, '.claude', 'skills', 'demo')
        [void](New-Item -ItemType Directory -Path $source, $pointer)
        $file = [System.IO.Path]::Combine($pointer, 'SKILL.md')
        [System.IO.File]::WriteAllText([System.IO.Path]::Combine($source, 'SKILL.md'), $front + "`nBody.`n")

        [System.IO.File]::WriteAllText($file, (Get-ExpectedPointer 'demo' $front))
        Assert-Equal @(Get-PointerProblems $dir).Count 0 'a matching pointer was refused'

        [System.IO.File]::WriteAllText($file, (Get-ExpectedPointer 'demo' $front).Replace('One.', 'Two.'))
        Assert-True ((Get-PointerProblems $dir) -match 'differs from its source') 'a drifted description was accepted'

        [System.IO.File]::WriteAllText([System.IO.Path]::Combine($pointer, 'notes.md'), 'x')
        Assert-True ((Get-PointerProblems $dir) -match 'demo/notes\.md is not a pointer') 'an extra file was accepted'

        Remove-Item -LiteralPath $file
        Assert-True ((Get-PointerProblems $dir) -match 'demo/SKILL\.md is missing') 'a missing pointer was accepted'
    } finally {
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}

Test-Case 'Gemini CLI is told to read AGENTS.md' {
    $settings = Read-Lf ([System.IO.Path]::Combine($RepoRoot, '.gemini', 'settings.json')) | ConvertFrom-Json
    Assert-True (@($settings.context.fileName) -ccontains 'AGENTS.md') '.gemini/settings.json: context.fileName lacks AGENTS.md'
}

Complete-Tests -Suite $suite
