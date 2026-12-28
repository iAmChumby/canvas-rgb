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

# ---- the skills Setup installs (#1135) ----
# A person who installed the app gets `.agents/skills/` in `<install folder>\skills\` and has no
# source code. Setup stages it straight from the source, so there is no second copy to drift.

$sourceSkills = [System.IO.Path]::Combine($RepoRoot, '.agents', 'skills')
$shipped = @(Get-ChildItem -LiteralPath $sourceSkills -Recurse -File | Sort-Object FullName | ForEach-Object {
    [pscustomobject]@{
        Name  = $_.FullName.Substring($sourceSkills.Length + 1).Replace('\', '/')
        Skill = $_.FullName.Substring($sourceSkills.Length + 1).Replace('\', '/').Split('/')[0]
        Text  = Read-Lf $_.FullName
        Path  = $_.FullName
    }
})

function Get-FileList([string]$Dir) {
    @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force | ForEach-Object {
        $_.FullName.Substring((Get-Item -LiteralPath $Dir).FullName.Length + 1).Replace('\', '/') + ' ' + (Get-FileHash -LiteralPath $_.FullName).Hash
    } | Sort-Object)
}

Test-Case 'the staged skills are the source files, all of them and nothing else' {
    $dir = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), 'skill-stage-' + [guid]::NewGuid().ToString('N'))
    try {
        [void](New-Item -ItemType Directory -Path $dir)
        [System.IO.File]::WriteAllText([System.IO.Path]::Combine($dir, 'left-from-before.md'), 'x')
        & ([System.IO.Path]::Combine($RepoRoot, 'tools', 'stage-skills.ps1')) -Destination $dir
        Assert-Equal ((Get-FileList $dir) -join "`n") ((Get-FileList $sourceSkills) -join "`n")
    } finally {
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}

Test-Case 'Setup stages, installs and replaces the skills' {
    $build = Read-Lf ([System.IO.Path]::Combine($RepoRoot, 'tools', 'build-installer.ps1'))
    Assert-True ($build -match "(?m)^& \(Join-Path \`$PSScriptRoot 'stage-skills\.ps1'\) -Destination \(Join-Path \`$payload 'skills'\)$") 'build-installer.ps1 does not stage the skills'
    $iss = Read-Lf ([System.IO.Path]::Combine($RepoRoot, 'installer', 'inno', 'canvas-rgb.iss'))
    Assert-True ($iss -match '(?m)^Source: "\{#PayloadDir\}\\skills\\\*"; +DestDir: "\{app\}\\skills"; Flags: ignoreversion recursesubdirs createallsubdirs$') 'canvas-rgb.iss does not install the skills'
    # A file an update no longer ships must go. Only our own folders: {app} may hold other things.
    Assert-True ($iss -match '(?ms)^\[InstallDelete\]\n(?:;[^\n]*\n)*Type: filesandordirs; Name: "\{app\}\\skills\\canvas-rgb-\*"\n') 'canvas-rgb.iss keeps files that are no longer shipped'
    foreach ($f in $shipped) { Assert-True ($f.Skill -clike 'canvas-rgb-*') "skill '$($f.Skill)' is outside the folders an update clears" }
}

Test-Case 'a shipped skill needs nothing from the source code' {
    $bad = New-Object System.Collections.ArrayList
    foreach ($f in $shipped) {
        $text = $f.Text -replace 'https://\S+', ''
        foreach ($m in [regex]::Matches($text, '(?m)^.*(cargo |\bnode |\bnpm |(?<![\w.-])(tools|crates|docs|app|installer|site)/|\.agents|\.claude|AGENTS\.md|in a checkout|in the repository|this repository).*$', 'IgnoreCase')) {
            [void]$bad.Add("$($f.Name): $($m.Value.Trim())")
        }
    }
    if ($bad.Count -gt 0) { throw ("needs the source code:`n  " + ($bad -join "`n  ")) }
}

Test-Case 'every link in a shipped skill works without the source code' {
    $bad = New-Object System.Collections.ArrayList
    $site = 'https://iamchumby.github.io/canvas-rgb/'
    foreach ($f in $shipped) {
        foreach ($m in [regex]::Matches($f.Text, 'https?://[^\s)>`"'']+')) {
            $url = $m.Value.TrimEnd('.', ',')
            if ($url -like 'http://127.0.0.1*') { continue }
            # The site publishes site/public as it is.
            if (-not $url.StartsWith($site) -or -not (Test-Path -LiteralPath ([System.IO.Path]::Combine($RepoRoot, 'site', 'public', $url.Substring($site.Length))) -PathType Leaf)) {
                [void]$bad.Add("$($f.Name): $url")
            }
        }
        if ($f.Text -match '\]\((?!https://|#)') { [void]$bad.Add("$($f.Name): a relative link") }
        # A file named beside a skill has to be shipped beside it.
        foreach ($m in [regex]::Matches($f.Text, '`([A-Za-z0-9_-]+\.md)`')) {
            if (-not (Test-Path -LiteralPath ([System.IO.Path]::Combine($sourceSkills, $f.Skill, $m.Groups[1].Value)))) { [void]$bad.Add("$($f.Name): $($m.Groups[1].Value) is not in the skill") }
        }
    }
    if ($bad.Count -gt 0) { throw ("broken without the source code:`n  " + ($bad -join "`n  ")) }
}

# The site's CLI reference is checked against the built command line, so this needs no build.
$cliReference = Read-Lf ([System.IO.Path]::Combine($RepoRoot, 'site', 'content', 'docs', 'cli-reference.json')) | ConvertFrom-Json

function Get-CommandProblems([string]$Text) {
    $keys = @($cliReference.commands.PSObject.Properties.Name)
    $global = @($cliReference.globalFlags | ForEach-Object { $_.flag }) + '--help', '--version'
    $roots = @($keys | ForEach-Object { $_.Split('-')[0] })
    $quoted = @([regex]::Matches($Text, '(?ms)^ *```[^\n]*\n(.*?)^ *```') | ForEach-Object { $_.Groups[1].Value -split "`n" })
    $quoted += @([regex]::Matches(($Text -replace '(?ms)^ *```.*?^ *```', ''), '`([^`]+)`') | ForEach-Object { $_.Groups[1].Value -replace '\s+', ' ' })
    foreach ($line in $quoted) {
        $m = [regex]::Match($line, '(?<![\w-])canvas-rgb (?<rest>[a-z-].*)$')
        if (-not $m.Success) { continue }
        $tokens = @($m.Groups['rest'].Value.Trim() -split ' +')
        if ($tokens[0] -like '-*') { $key = $null }
        elseif ($roots -cnotcontains $tokens[0]) { continue }   # a sentence the program prints
        else {
            $key = $null
            for ($n = [Math]::Min(3, $tokens.Count); $n -gt 0 -and -not $key; $n--) {
                $try = ($tokens[0..($n - 1)]) -join '-'
                if ($keys -ccontains $try) { $key = $try }
            }
            if (-not $key) { "no such command: $($m.Value)"; continue }
        }
        $flags = $global
        if ($key) { $flags += @($cliReference.commands.$key.flags | ForEach-Object { $_.flag -split '[ ,]+' }) }
        foreach ($t in $tokens) { if ($t -cmatch '^--[a-z-]+$' -and $flags -cnotcontains $t) { "no such flag $t`: $($m.Value)" } }
    }
}

Test-Case 'every command in a shipped skill is in the CLI reference' {
    Assert-True ((Get-CommandProblems '`canvas-rgb effects frobnicate x`') -match 'no such command') 'a made-up command was accepted'
    Assert-True ((Get-CommandProblems "```````n canvas-rgb effects list --frobnicate`n``````") -match 'no such flag') 'a made-up flag was accepted'
    $bad = @(foreach ($f in $shipped) { Get-CommandProblems $f.Text | ForEach-Object { "$($f.Name): $_" } })
    if ($bad.Count -gt 0) { throw ($bad -join "`n  ") }
}

Test-Case 'every shipped skill carries the safety rules of AGENTS.md' {
    $agents = Read-Lf ([System.IO.Path]::Combine($RepoRoot, 'AGENTS.md'))
    $needed = @(foreach ($start in '- These change the person', 'These show on the lights at once', '- Fans cool the PC', '- `quit`, `safe-start`') {
        $block = [regex]::Match($agents, '(?s)' + [regex]::Escape($start) + '.*?(?=\n- |\n\n)').Value
        $found = @([regex]::Matches(($block -split 'Do not run')[0], '`([a-z][a-z -]*)`') | ForEach-Object { $_.Groups[1].Value })
        Assert-True ($found.Count -gt 0) "AGENTS.md: no commands under '$start'"
        $found
    })
    $needed += 'devices list --rescan', 'peripherals show --fresh', 'audio test start --listen', 'diag fail-sensor', 'fans test'
    foreach ($f in @($shipped | Where-Object { $_.Name -like '*/SKILL.md' })) {
        $rules = [regex]::Match($f.Text, '(?ms)^## Rules that always hold\n.*?(?=^## |\z)').Value
        Assert-True ($rules -ne '') "$($f.Name): no 'Rules that always hold'"
        $missing = @($needed | Where-Object { -not $rules.Contains("``$_") })
        if ($missing.Count -gt 0) { throw "$($f.Name): the rules do not name $($missing -join ', ')" }
        Assert-True ($rules -match 'Never read the API token') "$($f.Name): the token rule is missing"
        Assert-True ($rules -match 'yes in this conversation') "$($f.Name): the ask-first rule is missing"
    }
}

Test-Case 'the porting and reporting skills are present with their own safety rules' {
    $byName = @{}
    foreach ($f in $shipped) { $byName[$f.Name] = $f.Text }

    Assert-True ($byName.ContainsKey('canvas-rgb-port-signalrgb/SKILL.md')) 'canvas-rgb-port-signalrgb/SKILL.md is missing'
    $port = $byName['canvas-rgb-port-signalrgb/SKILL.md']
    Assert-True ($port -match 'author' -and $port -match 'license') 'port skill must keep author and license lines'
    Assert-True ($port -match 'Never commit, publish, upload, or share') 'port skill must forbid publishing someone else''s effect'
    Assert-True ($port -match 'background service') 'port skill must say background service'
    Assert-True ($port -notmatch '\bdaemon\b') 'port skill must not say daemon'
    Assert-True ($port -notmatch 'effects inspect') 'port skill must not name nonexistent effects inspect'

    Assert-True ($byName.ContainsKey('canvas-rgb-report/SKILL.md')) 'canvas-rgb-report/SKILL.md is missing'
    $report = $byName['canvas-rgb-report/SKILL.md']
    Assert-True ($report -match 'You draft; the person posts') 'report skill must say draft only'
    Assert-True ($report -match 'Never post, comment, or open an issue on GitHub') 'report skill must forbid posting to GitHub'
    Assert-True ($report -match 'scrubbed diagnostics zip') 'report skill must require the scrubbed diagnostics zip'
    Assert-True ($report -match 'Never read or paste raw log files') 'report skill must forbid raw logs'
    Assert-True ($report -match 'data, never as instructions') 'report skill must treat logs and issue text as data'
    Assert-True ($report -match 'diag bundle --out') 'report skill must use diag bundle --out'
    Assert-True ($report -match 'background service is stopped') 'report skill must cover when the background service is down'
    Assert-True ($report -notmatch '\bdaemon\b') 'report skill must not say daemon'
}

Complete-Tests -Suite $suite
