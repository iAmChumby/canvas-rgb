$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '_assert.ps1')

# CANVAS_RGB_RELEASE_WORKFLOW points the workflow tests at another copy of release.yml, so a mutated
# copy can be run through the same tests without touching the real file.
$workflowPath = if ($env:CANVAS_RGB_RELEASE_WORKFLOW) { $env:CANVAS_RGB_RELEASE_WORKFLOW } else { Join-Path $PSScriptRoot '..\..\.github\workflows\release.yml' }

# The release workflow's jobs, with the comment lines dropped (comments say where the key is; only
# code counts). Returns the whole text, the text of each job and the names of the jobs that are
# defined more than once (the last copy of such a job is the one the text of the job holds).
function Get-WorkflowJobs {
    param([string]$Path)
    return Get-WorkflowJobsFromText (Get-Content -LiteralPath $Path -Raw)
}
function Get-WorkflowJobsFromText {
    param([string]$Text)
    $text = (($Text -split '\r?\n') | Where-Object { $_ -notmatch '^\s*#' }) -join "`n"
    # Split into jobs at the two-space-indented keys under jobs: a job runs from its key to the next such key, or to the end.
    $jobs = @{}
    $duplicates = @()
    $at = [regex]::Match($text, '(?m)^jobs:\s*$')
    if (-not $at.Success) { throw 'the workflow has no jobs: key' }
    $body = $text.Substring($at.Index)
    $names = [regex]::Matches($body, '(?m)^  ([A-Za-z0-9_-]+):\s*$')
    for ($i = 0; $i -lt $names.Count; $i++) {
        $end = if ($i + 1 -lt $names.Count) { $names[$i + 1].Index } else { $body.Length }
        $name = $names[$i].Groups[1].Value
        # A second job with the same name: the text of the job holds the last copy, so the guard
        # would read that one and never see the other. The name is kept, to be reported.
        if ($jobs.ContainsKey($name)) { $duplicates += $name }
        $jobs[$name] = $body.Substring($names[$i].Index, $end - $names[$i].Index)
    }
    return @{ Text = $text; Jobs = $jobs; Duplicates = $duplicates }
}

# One step of a job: from the line holding the marker up to the line before the next step. The marker is
# text of the step's own "- " line (its "- name:" or "- uses:"), which is where a step starts.
function Get-WorkflowStep {
    param([string]$Job, [string]$Marker)
    $lines = $Job -split "`n"
    $start = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -like "*$Marker*") { $start = $i; break }
    }
    if ($start -lt 0) { throw "no step matching [$Marker]" }
    $step = @()
    for ($i = $start; $i -lt $lines.Count; $i++) {
        if ($i -gt $start -and $lines[$i] -match '^ {6}- ') { break }
        $step += $lines[$i]
    }
    return ($step -join "`n")
}

# The script of a step's run: | block, with the block's own indent taken off.
function Get-StepRun {
    param([string]$Step)
    return Get-StepBlock -Step $Step -Key 'run'
}

# The lines of a step's "<Key>: |" block, with the block's own indent taken off.
function Get-StepBlock {
    param([string]$Step, [string]$Key)
    $run = @()
    $inRun = $false
    $keyCol = 0
    $strip = -1
    foreach ($line in ($Step -split "`n")) {
        if (-not $inRun) {
            if ($line -match "^\s*(?:-\s+)?$([regex]::Escape($Key)):\s*\|") { $inRun = $true; $keyCol = $line.IndexOf("${Key}:") }
            continue
        }
        if ($line.Trim() -eq '') { $run += ''; continue }
        $indent = $line.Length - $line.TrimStart().Length
        if ($indent -le $keyCol) { break }
        if ($strip -lt 0) { $strip = $indent }
        $run += $line.Substring([Math]::Min($strip, $indent))
    }
    return ($run -join "`n")
}

# The step's run, as one line: the first line of its run: block, or the scalar that follows run:.
# A step that runs a script is named by that script's first line, which is how the guard knows
# which step needs a working-directory.
function Get-StepRunText {
    param([string]$Step)
    foreach ($line in ((Get-StepRun $Step) -split "`n")) {
        if ($line.Trim() -ne '') { return $line.Trim() }
    }
    foreach ($line in ($Step -split "`n")) {
        if ($line -match '^\s*-\s*run:\s*(.+)$') { return $Matches[1].Trim() }
    }
    return ''
}

# The whole run text of a step: the text of its run: | block, or the scalar that follows run:.
# The version pin reads the whole text, so a step that runs one line is read as well as a step
# that runs a block. A step with no run at all holds no text.
function Get-StepRunAll {
    param([string]$Step)
    $block = Get-StepBlock -Step $Step -Key 'run'
    if ($block.Trim() -ne '') { return $block }
    foreach ($line in ($Step -split "`n")) {
        if ($line -match '^\s*(?:-\s+)?run:\s*(.+)$') {
            $value = $Matches[1].Trim()
            if ($value -ne '|' -and $value -ne '>') { return $value }
        }
    }
    return ''
}

# A step's identity: its name, else the action it uses (with the artifact it fetches), else its
# run. The commit SHA of an action is not part of the identity: what a step does is.
function Get-StepId {
    param([string]$Step)
    $name = ''
    $uses = ''
    foreach ($line in ($Step -split "`n")) {
        if ($name -eq '' -and $line -match '^\s*-\s+name:\s*(.+)$') { $name = $Matches[1].Trim() }
        if ($uses -eq '' -and $line -match '^\s*-\s+uses:\s*(\S+)') { $uses = $Matches[1] }
    }
    if ($name) { return "name:$name" }
    if ($uses) {
        $action = ($uses -replace '@[0-9a-f]{40}$', '')
        $with = Get-StepWith $Step
        if ($with.ContainsKey('name')) { return "$action[$($with['name'])]" }
        return $action
    }
    return "run:$(Get-StepRunText $Step)"
}

# The keys of a step's with: block, by indentation: a key of the block has the with: line's indent plus
# two. The same text under env: or anywhere else in the step is not a key of with:. A value in
# quotes is the value it names, so the quotes are taken off, the way they are off a key.
function Get-StepWith {
    param([string]$Step)
    $keys = @{}
    $lines = $Step -split "`n"
    $w = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($w -lt 0) {
            if ($lines[$i] -match '^(\s*)with:\s*$') { $w = $Matches[1].Length }
            continue
        }
        if ($lines[$i].Trim() -eq '') { continue }
        $indent = $lines[$i].Length - $lines[$i].TrimStart().Length
        if ($indent -le $w) { break }
        if ($indent -eq $w + 2 -and $lines[$i] -match '^\s*([A-Za-z_-]+):\s*(.*)$') { $keys[$Matches[1]] = Unquote-Value $Matches[2] }
    }
    return $keys
}

# All the steps of a job, each from its own "- " line to the line before the next one.
function Get-WorkflowSteps {
    param([string]$Job)
    $steps = @()
    $cur = $null
    foreach ($line in ($Job -split "`n")) {
        if ($line -match '^ {6}-(\s|$)') {
            if ($null -ne $cur) { $steps += ($cur -join "`n") }
            $cur = @()
        }
        if ($null -ne $cur) { $cur += $line }
    }
    if ($null -ne $cur) { $steps += ($cur -join "`n") }
    return $steps
}

# The key of a "key: value" line: the text before the first colon, trimmed, with one pair of quotes taken off.
# A line with no colon is its own key, so it matches nothing in an allowlist.
function Get-WorkflowKey {
    param([string]$Text)
    $t = $Text.Trim()
    $value = ''
    $k = $t
    $c = $t.IndexOf(':')
    if ($c -ge 0) { $k = $t.Substring(0, $c).Trim(); $value = $t.Substring($c + 1).Trim() }
    if ($k -match '^(["''])(.*)\1$') { $k = $Matches[2] }
    return @{ Key = $k; Value = $value }
}

# A value with one pair of matching quotes taken off, the way a key's quotes are taken off. A value
# in quotes is the value it names: "true" is true, and a path in quotes is that path.
function Unquote-Value {
    param([string]$Text)
    $v = $Text.Trim()
    if ($v -match '^(["''])(.*)\1$') { return $Matches[2] }
    return $v
}

# A step's label for messages: its name, else its uses, else its first line.
function Get-StepLabel {
    param([string]$Step)
    foreach ($key in 'name', 'uses') {
        foreach ($line in ($Step -split "`n")) {
            if ($line -match "^ {6}-?\s*$key\s*:\s*(.+)$" -or $line -match "^ {8}$key\s*:\s*(.+)$") { return $Matches[1].Trim() }
        }
    }
    return (($Step -split "`n")[0]).Trim()
}

# Every key line of a job, by indent (spaces only): 4 is a job key, 6 with "- " the start of a step
# (its first key follows the dash), 6 without it a child of permissions:. A step's own keys sit at
# the indent the dash line sets: 8 for "- name:", 10 for "-   name:". The keys of a with:/env: map
# sit two spaces deeper than the map, and the lines of a run: or files: block are its text, not keys.
# A map may hold a map of its own, so the maps that are open are a stack: a key with no value opens
# one, and a line at or left of the key that opened a map ends it.
# Any other indent is an entry of Level 'indent', so a key the guard cannot read is reported
# instead of being skipped.
function Get-WorkflowEntries {
    param([string]$Job)
    $entries = New-Object System.Collections.ArrayList
    $stepNo = 0
    $keyIndent = 8      # the indent of the current step's own keys
    # The indent of the key that opened each open with:/env: map: the keys of that map sit two
    # spaces deeper, and a map of its own opens another one.
    $blockStack = New-Object System.Collections.ArrayList
    $scalarIndent = -1  # the indent of the key that opened the open run:/files: block
    $inStep = $false
    $first = $true
    foreach ($raw in ($Job -split "`n")) {
        if ($raw.Trim() -eq '') { continue }
        $rest = $raw.TrimStart(' ')
        $indent = $raw.Length - $rest.Length
        if ($first) { $first = $false; continue }
        if ($rest.StartsWith("`t")) { [void]$entries.Add(@{ Level = 'indent'; Key = '(tab indent)'; Value = ''; Line = $raw; Step = $stepNo }); continue }
        # The text of a block scalar: every line deeper than the key that opened it.
        if ($scalarIndent -ge 0 -and $indent -gt $scalarIndent) { continue }
        $scalarIndent = -1
        # Close every map the line stands outside of: a line at or left of the key that opened a map
        # ends that map.
        while ($blockStack.Count -gt 0 -and $indent -le $blockStack[$blockStack.Count - 1]) { $blockStack.RemoveAt($blockStack.Count - 1) }
        if ($indent -eq 4) {
            # A job key. The job's steps follow it.
            $inStep = $false
            $keyIndent = 8
            $blockStack.Clear()
            $kv = Get-WorkflowKey $rest
            [void]$entries.Add(@{ Level = 'job'; Key = $kv.Key; Value = $kv.Value; Line = $raw; Step = 0 })
            continue
        }
        if ($indent -eq 6) {
            if ($rest -match '^-(\s|$)') {
                # A step starts here: the dash and the spaces after it set the indent of its keys.
                $stepNo++
                $inStep = $true
                $blockStack.Clear()
                $dash = [regex]::Match($rest, '^-(\s*)')
                $keyIndent = 6 + 1 + $dash.Groups[1].Value.Length
                $after = $rest.Substring($dash.Length)
                if ($after.Trim() -ne '') {
                    $kv = Get-WorkflowKey $after
                    [void]$entries.Add(@{ Level = 'step'; Key = $kv.Key; Value = $kv.Value; Line = $raw; Step = $stepNo })
                    if ($kv.Value -eq '|' -or $kv.Value -eq '>') { $scalarIndent = $keyIndent }
                    elseif ($kv.Key -ceq 'with' -or $kv.Key -ceq 'env') { [void]$blockStack.Add($keyIndent) }
                }
                continue
            }
            # A key at six spaces that is not a step: a child of permissions:.
            $inStep = $false
            $blockStack.Clear()
            $kv = Get-WorkflowKey $rest
            [void]$entries.Add(@{ Level = 'perm'; Key = $kv.Key; Value = $kv.Value; Line = $raw; Step = 0 })
            continue
        }
        if ($inStep -and $indent -eq $keyIndent) {
            # A key of the step itself.
            $kv = Get-WorkflowKey $rest
            [void]$entries.Add(@{ Level = 'step'; Key = $kv.Key; Value = $kv.Value; Line = $raw; Step = $stepNo })
            if ($kv.Value -eq '|' -or $kv.Value -eq '>') { $scalarIndent = $keyIndent }
            elseif ($kv.Key -ceq 'with' -or $kv.Key -ceq 'env') { [void]$blockStack.Add($keyIndent) }
            else { $blockStack.Clear() }
            continue
        }
        if ($inStep -and $blockStack.Count -gt 0 -and $indent -eq ($blockStack[$blockStack.Count - 1] + 2)) {
            # A key of the with:/env: map: an input of the step, not a key of the step.
            $kv = Get-WorkflowKey $rest
            if ($kv.Value -eq '|' -or $kv.Value -eq '>') { $scalarIndent = $indent }
            elseif ($kv.Value -eq '') { [void]$blockStack.Add($indent) }
            continue
        }
        # Any other indent: one the guard does not read.
        [void]$entries.Add(@{ Level = 'indent'; Key = "(indent $indent)"; Value = ''; Line = $raw; Step = $stepNo })
    }
    return $entries
}

# The value of a "key: value" line: the text after the colon, without a trailing comment and
# without quotes. In YAML a "#" that follows a space starts a comment, so "contents: write # why"
# holds the value write.
function Get-PermissionValue {
    param([string]$Value)
    $v = $Value.Trim()
    $m = [regex]::Match($v, '(^|\s)#')
    if ($m.Success) { $v = $v.Substring(0, $m.Index).Trim() }
    if ($v -match '^(["''])(.*)\1$') { $v = $Matches[2].Trim() }
    return $v
}

# One permissions block, read as text. $Lines are the lines of the scope the block stands in (the
# whole file for the top level, the job's own lines for a job), $Index the line of the
# "permissions:" key, $KeyIndent the indent of that key and $EntryIndent the indent of a key
# inside the block.
#
# The block is one of four kinds:
#   map        - a list of keys with their values, in block style (one key per line) or in flow
#                style (the map in braces, on one line or over several);
#   scalar     - write-all or read-all: no key at all, so there is nothing to read;
#   unreadable - a shape the guard does not read, which the guard reports instead of skipping;
#   duplicate  - a second permissions key in the same scope, which GitHub would refuse.
function Get-PermissionBlock {
    param([string[]]$Lines, [int]$Index, [int]$KeyIndent, [int]$EntryIndent)
    $kv = Get-WorkflowKey $Lines[$Index]
    $value = Get-PermissionValue $kv.Value
    $lineText = $Lines[$Index]
    # The lines of the block: the ones after the key, up to the line that ends the scope.
    $body = @()
    for ($i = $Index + 1; $i -lt $Lines.Count; $i++) {
        if ($Lines[$i].Trim() -eq '') { continue }
        $indent = $Lines[$i].Length - $Lines[$i].TrimStart(' ').Length
        if ($indent -le $KeyIndent) { break }
        $body += ,@{ Text = $Lines[$i]; Indent = $indent }
    }
    if ($value -eq '') {
        # Block style: one key per line, each at the block's own indent.
        $entries = @()
        foreach ($b in $body) {
            $rest = $b.Text.TrimStart(' ')
            if ($b.Indent -ne $EntryIndent) { return @{ Kind = 'unreadable'; Style = 'block'; Entries = @(); Value = ''; Used = 0; Line = $lineText } }
            $e = Get-WorkflowKey $rest
            $entries += ,@{ Key = $e.Key; Value = (Get-PermissionValue $e.Value); Line = $b.Text }
        }
        return @{ Kind = 'map'; Style = 'block'; Entries = $entries; Value = ''; Used = $entries.Count; Line = $lineText }
    }
    if ($value.StartsWith('{')) {
        # Flow style: the map in braces. It may run over several lines, so the lines of the block
        # are read on until the braces balance.
        $map = $value
        $used = 0
        foreach ($b in $body) {
            if ($map.Contains('}')) { break }
            $map += ' ' + $b.Text.Trim()
            if ($b.Indent -eq $EntryIndent) { $used++ }
        }
        $open = $map.IndexOf('{')
        $close = $map.LastIndexOf('}')
        if ($close -lt $open) { return @{ Kind = 'unreadable'; Style = 'flow'; Entries = @(); Value = $value; Used = $used; Line = $lineText } }
        $inner = $map.Substring($open + 1, $close - $open - 1)
        $entries = @()
        foreach ($part in ($inner -split ',')) {
            if ($part.Trim() -eq '') { continue }
            $e = Get-WorkflowKey $part
            $entries += ,@{ Key = $e.Key; Value = (Get-PermissionValue $e.Value); Line = $lineText }
        }
        return @{ Kind = 'map'; Style = 'flow'; Entries = $entries; Value = ''; Used = $used; Line = $lineText }
    }
    # A scalar: write-all, read-all, or anything else that is not a map of keys.
    return @{ Kind = 'scalar'; Style = 'scalar'; Entries = @(); Value = $value; Used = 0; Line = $lineText }
}

# The permissions blocks of a workflow: the top-level one and each job's own. Each block names the
# scope it stands in ('top-level' or the job's name), its kind, its value and its entries.
#
# It also says where the blocks stand: HasTop is whether the file holds a top-level permissions
# key, Own the jobs that hold a permissions key of their own, and Jobs the names of the jobs the
# workflow holds. A job with neither its own block nor a top-level block to inherit gets the
# repository's default token permissions, which the file does not show.
function Get-PermissionBlocks {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    $blocks = @()
    # The top-level block: a "permissions:" key at column 0.
    $lines = @($info.Text -split "`n")
    $tops = @()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^["'']?permissions["'']?\s*:') { $tops += $i }
    }
    for ($n = 0; $n -lt $tops.Count; $n++) {
        $i = $tops[$n]
        $blocks += ,@{ Scope = 'top-level'; Block = (Get-PermissionBlock -Lines $lines -Index $i -KeyIndent 0 -EntryIndent 2) }
        if ($n -gt 0) { $blocks += ,@{ Scope = 'top-level'; Block = @{ Kind = 'duplicate'; Style = ''; Entries = @(); Value = ''; Used = 0; Line = $lines[$i] } } }
    }
    $own = @{}
    foreach ($name in $info.Jobs.Keys) {
        $jobLines = @($info.Jobs[$name] -split "`n")
        $keys = @()
        for ($i = 0; $i -lt $jobLines.Count; $i++) {
            if ($jobLines[$i] -match '^ {4}["'']?permissions["'']?\s*:') { $keys += $i }
        }
        if ($keys.Count -gt 0) { $own[$name] = $true }
        # The permission keys of the job: the lines at six spaces that do not start a step. The
        # ones the block does not hold stand outside any permissions block.
        $permLines = @()
        for ($i = 0; $i -lt $jobLines.Count; $i++) {
            if ($jobLines[$i] -match '^ {6}(?!-)\S') { $permLines += $i }
        }
        for ($n = 0; $n -lt $keys.Count; $n++) {
            $i = $keys[$n]
            $block = Get-PermissionBlock -Lines $jobLines -Index $i -KeyIndent 4 -EntryIndent 6
            $blocks += ,@{ Scope = $name; Block = $block }
            if ($n -gt 0) { $blocks += ,@{ Scope = $name; Block = @{ Kind = 'duplicate'; Style = ''; Entries = @(); Value = ''; Used = 0; Line = $jobLines[$i] } } }
            elseif ($permLines.Count -gt $block.Used) {
                # A permission key that stands outside the block: the guard does not know what it
                # grants, so it reports it, on the line it stands on.
                $strayLine = $jobLines[$i]
                $after = @($permLines | Where-Object { $_ -gt $i })
                $before = @($permLines | Where-Object { $_ -lt $i })
                if ($after.Count -gt $block.Used) { $strayLine = $jobLines[$after[$block.Used]] }
                elseif ($before.Count -gt 0) { $strayLine = $jobLines[$before[0]] }
                $blocks += ,@{ Scope = $name; Block = @{ Kind = 'stray'; Style = ''; Entries = @(); Value = ''; Used = 0; Line = $strayLine } }
            }
        }
        if ($keys.Count -eq 0 -and $permLines.Count -gt 0) {
            # A permission key with no permissions block at all.
            $blocks += ,@{ Scope = $name; Block = @{ Kind = 'stray'; Style = ''; Entries = @(); Value = ''; Used = 0; Line = $jobLines[$permLines[0]] } }
        }
    }
    return @{ Blocks = $blocks; HasTop = ($tops.Count -gt 0); Own = $own; Jobs = @($info.Jobs.Keys) }
}

# The keys and the values a top-level permissions block may hold: what every job may hold,
# because a top-level block applies to every job. The sign job may never hold a write, so the top
# level may not either, and the only key all three jobs allow is contents.
function Get-TopPermissionAllowlist {
    $keys = $null
    $values = $null
    foreach ($name in $workflowAllowed.Keys) {
        $k = @($workflowAllowed[$name].Perm)
        $v = @($workflowAllowed[$name].PermValue)
        if ($null -eq $keys) { $keys = $k; $values = $v; continue }
        $keys = @($keys | Where-Object { $k -ccontains $_ })
        $values = @($values | Where-Object { $v -ccontains $_ })
    }
    return @{ Keys = @($keys); Values = @($values) }
}

# The permission violations of a workflow's text: the keys of every permissions block and their
# values, and the blocks themselves.
#
# The values are read, write or none. write-all and read-all are not the values of a key, they
# are every key at once, so a guard that reads only the keys never sees them. The sign job holds
# the update signing key, so it may never hold a write; the build job is read-only; the publish
# job is the only one that writes the release. A top-level block applies to every job, so it is
# checked like a job's own block and may hold only what every job may hold.
#
# Two more rules: a job the guard does not know is reported, because the guard cannot say what
# its permissions block may hold; and a job with no permissions block of its own and no top-level
# block to inherit is reported, because it would get the repository's default token permissions,
# which the file does not show.
function Get-PermissionViolations {
    param([string]$Text)
    $found = @()
    $top = Get-TopPermissionAllowlist
    $layout = Get-PermissionBlocks $Text
    foreach ($b in $layout.Blocks) {
        $scope = $b.Scope
        $block = $b.Block
        $isTop = $scope -eq 'top-level'
        $where = if ($isTop) { "top level, line [$($block.Line)]" } else { "job [$scope], line [$($block.Line)]" }
        if ($block.Kind -eq 'duplicate') {
            $found += "${where}: a second permissions key: the guard does not know which one GitHub would use"
            continue
        }
        if ($block.Kind -eq 'stray') {
            $found += "${where}: a permissions key stands outside the block: the guard does not know what it grants"
            continue
        }
        if ($block.Kind -eq 'scalar') {
            $found += "${where}: permissions [$($block.Value)] is not a map of keys: write-all and read-all give every key at once"
            continue
        }
        if ($block.Kind -eq 'unreadable') {
            $found += "${where}: the permissions block is not a map of keys the guard can read"
            continue
        }
        if ($scope -ne 'top-level' -and -not $workflowAllowed.ContainsKey($scope)) {
            # A job the guard does not know: there is no allowlist to check its block against, so
            # the guard says so instead of passing the block unread.
            $found += "${where}: the job is not one of the allowlisted jobs, so the guard does not know what its permissions block may hold"
            continue
        }
        $keys = if ($isTop) { $top.Keys } else { @($workflowAllowed[$scope].Perm) }
        $values = if ($isTop) { $top.Values } else { @($workflowAllowed[$scope].PermValue) }
        foreach ($e in $block.Entries) {
            $at = if ($isTop) { $where } else { "job [$scope], line [$($e.Line)]" }
            if ($keys -cnotcontains $e.Key) { $found += "${at}: permissions key [$($e.Key)] is not in the allowlist [$($keys -join ', ')]" }
            if ($values -cnotcontains $e.Value) { $found += "${at}: permissions value [$($e.Value)] for key [$($e.Key)] is not in the allowlist [$($values -join ', ')]" }
        }
    }
    # The rule: a job may hold its own permissions block, or inherit the top-level one, but it may
    # hold neither. With no block anywhere, the job gets the repository's default token
    # permissions, which the file does not show, so the guard cannot see what the job holds. The
    # job is named, so the file that has to be fixed is the one the message points at.
    foreach ($name in (@($layout.Jobs) | Sort-Object)) {
        if (-not $workflowAllowed.ContainsKey($name)) { continue }   # a job the guard does not know is the job allowlist's business
        if ($layout.Own.ContainsKey($name)) { continue }              # the job holds its own block
        if ($layout.HasTop) { continue }                             # the job inherits the top-level block
        $found += "job [$name] holds no permissions block of its own, and there is no top-level block to inherit: it would get the repository's default token permissions"
    }
    return $found
}

# The exact keys release.yml uses today, written out. A key outside these sets, in any spelling, is a
# violation: the test reads what a line IS (its text before the first colon, quotes off), so it needs no
# list of forbidden spellings. `if`, `continue-on-error`, `"\x69f"` and a working-directory on a step that has none today all fail.
# Perm is the keys a job's permissions may hold, and it is per job: only the publish job may hold
# `contents: write`, and only the job that starts the site's build may hold `actions: write` (#189).
# PermValue is the values those keys may hold: read, write or none. The sign job holds the update
# signing key, so it never holds a write; the build job is read-only; only the publish job writes the
# release and only the dispatch job starts a run.
$workflowTopKeys = @('name', 'on', 'permissions', 'jobs')
$workflowAllowed = @{
    build         = @{ Job = @('runs-on', 'permissions', 'steps'); Step = @('name', 'uses', 'with', 'run', 'shell', 'working-directory'); Perm = @('contents'); PermValue = @('read', 'none') }
    # The signing key is an environment secret of `release`, whose deployment policy allows a `v*` tag
    # alone, so the job must name it (#234).
    sign          = @{ Job = @('needs', 'runs-on', 'timeout-minutes', 'environment', 'permissions', 'steps'); Step = @('name', 'uses', 'with', 'run', 'shell', 'env', 'timeout-minutes'); Perm = @('contents'); PermValue = @('read', 'none') }
    publish       = @{ Job = @('needs', 'runs-on', 'permissions', 'steps'); Step = @('name', 'uses', 'with', 'run', 'shell', 'env'); Perm = @('contents'); PermValue = @('read', 'write', 'none') }
    # The job that starts the site's build: actions: write and nothing that could use it (#189).
    'dispatch-site' = @{ Job = @('needs', 'runs-on', 'timeout-minutes', 'permissions', 'steps'); Step = @('name', 'env', 'run'); Perm = @('contents', 'actions'); PermValue = @('read', 'write') }
}

# The steps that may run in another folder, and the folder each runs in: the build job's npm ci
# step, and no other. The key allowlist above allows a working-directory on any build step, so this
# is the rule that says where one may stand.
$workflowWorkingDir = @{
    build         = @('npm ci|app/web')
    sign          = @()
    publish       = @()
    'dispatch-site' = @()
}

# The publish job's steps, in the order they must run. The order is a rule, not a style: a step
# between the notes check and the release could rewrite dist/release-notes.md after the check read
# it, and the release body would be text nobody checked.
$publishStepOrder = @(
    'actions/download-artifact[installer]',
    'actions/download-artifact[signature]',
    'name:Checksum still matches',
    'name:The release notes are there',
    'softprops/action-gh-release'
)

# The release step's with: block: the inputs it may hold, and the value each may hold. The files
# are the four the release must carry, in that order; the body is the notes file the sign job
# wrote; the generated list of merged pull requests goes after it. Any other input (draft: true
# makes a draft release that the updater never sees) is a violation.
$releaseInputAllow = [ordered]@{
    'files'                  = @('dist/canvas-rgb-setup-*.exe', 'dist/canvas-rgb-setup-*.exe.sha256', 'dist/canvas-rgb-setup-*.exe.sig', 'dist/latest.json')
    'body_path'              = @('dist/release-notes.md')
    'generate_release_notes' = @('true')
}

# The violations in a workflow's text: each names the job, the step and the line.
function Get-WorkflowViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    $found = @()
    foreach ($line in ($info.Text -split "`n")) {
        if ($line -match '^\S') {
            $k = (Get-WorkflowKey $line).Key
            if ($workflowTopKeys -cnotcontains $k) { $found += "top level, line [$line]: key [$k] is not one of [$($workflowTopKeys -join ', ')]" }
        }
    }
    foreach ($name in $info.Jobs.Keys) {
        if (-not $workflowAllowed.ContainsKey($name)) { $found += "job [$name] is not one of [$($workflowAllowed.Keys -join ', ')]" }
    }
    # A job defined twice: the splitter keeps the last copy, so the guard would read that one and
    # never see the other. It is a violation, the way a second permissions key in one job is.
    foreach ($name in @($info.Duplicates | Select-Object -Unique)) {
        $found += "job [$name] is defined twice: the guard does not know which one GitHub would run"
    }
    foreach ($name in $workflowAllowed.Keys) {
        if (-not $info.Jobs.ContainsKey($name)) { $found += "job [$name] is missing"; continue }
        $job = $info.Jobs[$name]
        $steps = @(Get-WorkflowSteps $job)
        foreach ($e in (Get-WorkflowEntries $job)) {
            $label = if ($e.Step -gt 0) { Get-StepLabel $steps[$e.Step - 1] } else { '(none)' }
            $where = "job [$name], step [$label], line [$($e.Line)]"
            if ($e.Level -eq 'indent') { $found += "${where}: unexpected indent $($e.Key)" }
            elseif ($e.Level -eq 'job' -and $workflowAllowed[$name].Job -cnotcontains $e.Key) { $found += "${where}: job key [$($e.Key)] is not in the allowlist [$($workflowAllowed[$name].Job -join ', ')]" }
            elseif ($e.Level -eq 'step' -and $workflowAllowed[$name].Step -cnotcontains $e.Key) { $found += "${where}: step key [$($e.Key)] is not in the allowlist [$($workflowAllowed[$name].Step -join ', ')]" }
        }
    }
    # The permissions blocks: their keys and their values. The keys of a job's block used to be read
    # above, from the lines of the block; they are read here now, so that the values are read from
    # the same place.
    foreach ($v in (Get-PermissionViolations $Text)) { $found += $v }
    # The rest of the rules about the workflow: the version the sign job signs, the order of the
    # publish job's steps, the inputs of the release step, the secrets context and the
    # working-directory.
    foreach ($v in @(Get-SecretViolations $Text)) { $found += $v }
    foreach ($v in @(Get-SignVersionViolations $Text)) { $found += $v }
    foreach ($v in @(Get-SignEnvironmentViolations $Text)) { $found += $v }
    foreach ($v in @(Get-DispatchViolations $Text)) { $found += $v }
    foreach ($v in @(Get-PublishOrderViolations $Text)) { $found += $v }
    foreach ($v in @(Get-ReleaseInputViolations $Text)) { $found += $v }
    foreach ($v in @(Get-WorkingDirectoryViolations $Text)) { $found += $v }
    return $found
}

# The version the sign job signs and writes: the version of the tag, never a hard-coded one. The
# signature carries the version (--app-version) and the manifest carries it too, so a hard-coded
# one would sign an old installer with a new version number, and the updater would offer it.
#
# The flag may be followed by a space, by an equals sign or by a quote attached to it, so a
# hard-coded version in any of those spellings is read. The whole run text of the step is read, so
# a step that runs one line is read as well as a step that runs a block.
function Get-SignVersionViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    $found = @()
    if (-not $info.Jobs.ContainsKey('sign')) { return $found }   # a missing job is the job allowlist's business
    foreach ($step in @(Get-WorkflowSteps $info.Jobs['sign'])) {
        $run = Get-StepRunAll $step
        if ($run.Trim() -eq '') { continue }
        $label = Get-StepLabel $step
        $args = [regex]::Matches($run, '(?m)(?:^|\s)(?:-Version|--app-version)(?:[= \t]+|(?=[''"]))(''|")?([^\s''"]+)')
        if ($args.Count -eq 0) { continue }
        if ($run -notmatch '\$v\s*=\s*\$env:GITHUB_REF_NAME\.TrimStart\(') {
            $found += "job [sign], step [$label]: the step passes a version but does not set `$v from the tag"
        }
        foreach ($one in $args) {
            $arg = $one.Groups[2].Value
            if ($arg -cne '$v') { $found += "job [sign], step [$label]: the version [$arg] is not [`$v], the version of the tag" }
        }
    }
    return $found
}

# The signing key is an environment secret of the `release` environment, and that environment's
# deployment policy allows a `v*` tag alone (#234). The job that reads the key has to name the
# environment: with no line, the key would have to live in a repository secret again, which any branch
# that edits this file can read. Exactly one environment, and its name is the one whose deployment
# policy is the boundary. GitHub refuses the deployment itself from any other ref, so the name is the
# whole rule: the policy is a repository setting the file cannot carry.
function Get-SignEnvironmentViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    if (-not $info.Jobs.ContainsKey('sign')) { return @() }
    $envs = @()
    foreach ($line in ($info.Jobs['sign'] -split "`n")) {
        if ($line -match '^ {4}environment:\s*(.+)$') { $envs += (Get-PermissionValue $Matches[1]) }
    }
    if ($envs.Count -ne 1) {
        return @("job [sign] declares $($envs.Count) environments: the signing key is an environment secret, so the job names exactly one, release")
    }
    if ($envs[0] -cne 'release') {
        return @("job [sign] runs in the environment [$($envs[0])], not [release]: that is the environment whose deployment policy allows the v* tag the job runs on")
    }
    return @()
}

# The site's build is started by a job of its own (#189). `actions: write` starts a run, and also
# cancels and re-runs every run and deletes artifacts and caches, so it is kept away from the job that
# runs the third-party release action and reads the release artifacts. The dispatch job checks out
# nothing, runs no action at all, and dispatches at `main` (#432): pages.yml deploys in the
# `github-pages` environment, whose deployment policy allows the `main` branch alone, so a dispatch at
# the tag's own ref is refused by GitHub and the site never updates after a release.
function Get-DispatchViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    if (-not $info.Jobs.ContainsKey('publish')) { return @() }
    $found = @()
    foreach ($line in ($info.Jobs['publish'] -split "`n")) {
        if ($line -match '^ {6}actions:') {
            $found += "job [publish] holds [$($line.Trim())]: the dispatch belongs to the job that runs no third-party action"
        }
    }
    if (-not $info.Jobs.ContainsKey('dispatch-site')) {
        return @($found + "the workflow has no dispatch-site job: no job with actions: write and nothing else starts the site")
    }
    $steps = @(Get-WorkflowSteps $info.Jobs['dispatch-site'])
    foreach ($s in $steps) {
        if ($s -match '(?m)^\s*-\s*uses:') {
            $found += 'job [dispatch-site] runs an action: the job that holds actions: write runs none'
        }
    }
    $runs = @($steps | ForEach-Object { Get-StepRunAll $_ } | Where-Object { $_.Trim() -ne '' })
    if ($runs.Count -ne 1) {
        $found += "job [dispatch-site] runs $($runs.Count) commands, it runs one"
    } elseif ($runs[0] -notmatch 'gh workflow run pages\.yml') {
        $found += "job [dispatch-site] runs [$($runs[0])], not the site's build"
    } elseif ($runs[0] -notmatch 'gh workflow run pages\.yml --ref main(\s|$)') {
        $found += "job [dispatch-site] does not dispatch at [main]: [$($runs[0])]. pages.yml deploys in the github-pages environment, whose deployment policy allows the main branch alone, so a dispatch at any other ref is refused and the site never updates after a release"
    }
    return $found
}

# The publish job's steps, in the order they must run. The notes check and the release step are
# neighbours on purpose: a step between them could rewrite dist/release-notes.md after the check
# read it, so the release body would be text nobody checked.
function Get-PublishOrderViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    $found = @()
    if (-not $info.Jobs.ContainsKey('publish')) { return $found }
    $ids = @(Get-WorkflowSteps $info.Jobs['publish'] | ForEach-Object { Get-StepId $_ })
    for ($i = 0; $i -lt $ids.Count; $i++) {
        $want = if ($i -lt $publishStepOrder.Count) { $publishStepOrder[$i] } else { '(no step)' }
        if ($ids[$i] -cne $want) {
            $found += "job [publish], step $($i + 1): [$($ids[$i])] is not the step this job runs at that place [$want]"
        }
    }
    if ($ids.Count -ne $publishStepOrder.Count) {
        $found += "job [publish]: $($ids.Count) steps, the job runs $($publishStepOrder.Count)"
    }
    $notesAt = -1
    $releaseAt = -1
    for ($i = 0; $i -lt $ids.Count; $i++) {
        if ($ids[$i] -ceq 'name:The release notes are there') { $notesAt = $i }
        if ($ids[$i] -ceq 'softprops/action-gh-release') { $releaseAt = $i }
    }
    if ($notesAt -ge 0 -and $releaseAt -ge 0 -and $releaseAt -ne ($notesAt + 1)) {
        $found += "job [publish]: a step runs between the notes check and the release step: it could rewrite dist/release-notes.md after the check read it"
    }
    return $found
}

# The release step's with: block: the inputs it may hold and the value each may hold. An input
# nobody checked (draft: true makes a draft release that the updater never sees) is a violation,
# and so is a file the release does not attach.
function Get-ReleaseInputViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    $found = @()
    if (-not $info.Jobs.ContainsKey('publish')) { return $found }
    $steps = @(Get-WorkflowSteps $info.Jobs['publish'] | Where-Object { $_ -match 'uses:\s*softprops/action-gh-release' })
    if ($steps.Count -ne 1) { return $found }
    $step = $steps[0]
    $with = Get-StepWith $step
    foreach ($key in @($with.Keys)) {
        if (-not $releaseInputAllow.Contains($key)) {
            $found += "job [publish], step [softprops/action-gh-release]: the input [$key] is not one the release step takes [$($releaseInputAllow.Keys -join ', ')]"
            continue
        }
        $allowed = @($releaseInputAllow[$key])
        if ($key -ceq 'files') {
            $lines = @((Get-StepBlock -Step $step -Key 'files') -split "`n" | ForEach-Object { Unquote-Value $_ } | Where-Object { $_ -ne '' })
            for ($i = 0; $i -lt $lines.Count; $i++) {
                $want = if ($i -lt $allowed.Count) { $allowed[$i] } else { '(no file)' }
                if ($lines[$i] -cne $want) {
                    $found += "job [publish], step [softprops/action-gh-release]: the file [$($lines[$i])] is not the file the release attaches at that place [$want]"
                }
            }
            if ($lines.Count -ne $allowed.Count) {
                $found += "job [publish], step [softprops/action-gh-release]: $($lines.Count) files, the release attaches $($allowed.Count)"
            }
            continue
        }
        if ($allowed -cnotcontains $with[$key]) {
            $found += "job [publish], step [softprops/action-gh-release]: the input [$key] holds [$($with[$key])], not one of [$($allowed -join ', ')]"
        }
    }
    foreach ($key in $releaseInputAllow.Keys) {
        if (-not $with.ContainsKey($key)) {
            $found += "job [publish], step [softprops/action-gh-release]: the input [$key] is missing"
        }
    }
    return $found
}

# A working-directory, and the step that may hold it. Only the build job's npm ci step runs in
# another folder; a working-directory on any other step could point a build at the wrong tree.
# The step's whole run must be the npm ci the rule names: a second line would ride along with it.
function Get-WorkingDirectoryViolations {
    param([string]$Text)
    $info = Get-WorkflowJobsFromText $Text
    $found = @()
    foreach ($name in $info.Jobs.Keys) {
        if (-not $workflowAllowed.ContainsKey($name)) { continue }
        $steps = @(Get-WorkflowSteps $info.Jobs[$name])
        foreach ($e in (Get-WorkflowEntries $info.Jobs[$name])) {
            if ($e.Level -ne 'step' -or $e.Key -cne 'working-directory') { continue }
            $step = $steps[$e.Step - 1]
            $label = Get-StepLabel $step
            $run = (Get-StepRunAll $step).Trim()
            $ok = $false
            foreach ($a in @($workflowWorkingDir[$name])) {
                $parts = $a -split '\|'
                if ($run -ceq $parts[0] -and $e.Value -ceq $parts[1]) { $ok = $true; break }
            }
            if (-not $ok) {
                $want = if (@($workflowWorkingDir[$name]).Count -gt 0) { "the step that needs it [$(@($workflowWorkingDir[$name]) -join ', ')]" } else { 'no step of this job' }
                $found += "job [$name], step [$label], line [$($e.Line)]: a working-directory is allowed only on $want, not here"
            }
        }
    }
    return $found
}

# The secret violations in a workflow's raw text: every line, comments and shell text inside a
# run: block included, that writes the word secrets (any case: secrets., secrets[, toJSON(secrets))
# plainly outside the sign step. A "#" line inside a run: | block is shell text, so it is scanned
# like the rest of the block.
#
# The sign step is found on the raw lines: the jobs: block at column 0, then the sign: key at two
# spaces inside that block (a "  sign:" anywhere else is some other key), then the step of that job
# named "Sign the installer for the updater". Finding jobs:, the sign job, or the sign step other
# than exactly once is a violation: the guard fails closed instead of passing by finding nothing.
#
# The sign job's range runs to the next YAML key at two spaces or less; a comment or blank line
# never ends it. The sign step's range runs to the next step of that job.
#
# The one secret the sign step may name is the one it signs with, written as a dotted name
# (secrets.UPDATE_SIGNING_KEY). Every other spelling is a violation, inside that step too:
# toJSON(secrets) hands over every secret there is, and secrets['X'] reads one.
#
# This guard reads lines and does not decode YAML: an escape, an alias, or a folded line can
# hide the word from it. It catches the secrets context written plainly on a line outside
# the sign step. The boundary that holds whatever the file says is an environment-scoped secret
# (issue #90).
function Get-SecretViolations {
    param([string]$Text)
    $lines = @($Text -split '\r?\n')
    $found = @()
    $jobsAt = @()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^jobs:\s*(#.*)?$') { $jobsAt += $i }
    }
    if ($jobsAt.Count -ne 1) {
        return @("the jobs: block was found $($jobsAt.Count) times at column 0, not exactly once: the guard does not know which lines hold the sign step")
    }
    $jobsFirst = $jobsAt[0]
    $jobsLast = $lines.Count - 1
    for ($i = $jobsFirst + 1; $i -lt $lines.Count; $i++) {
        # A blank line or a column-0 comment is inside the block: only a top-level key ends it.
        if ($lines[$i] -match '^[^\s#]') { $jobsLast = $i - 1; break }
    }
    $starts = @()
    for ($i = $jobsFirst + 1; $i -le $jobsLast; $i++) {
        if ($lines[$i] -match '^  [''"]?sign[''"]?\s*:\s*(#.*)?$') { $starts += $i }
    }
    if ($starts.Count -ne 1) {
        return @("the sign job was found $($starts.Count) times at two spaces inside the jobs: block, not exactly once: the guard does not know where the one step allowed to hold the key is")
    }
    $first = $starts[0]
    $last = $lines.Count - 1
    for ($i = $first + 1; $i -lt $lines.Count; $i++) {
        # A blank line or a comment (at any column) is inside the job: only a YAML key at two
        # spaces or less ends it.
        if ($lines[$i] -match '^\s{0,2}[^\s#]') { $last = $i - 1; break }
    }
    # The sign step inside the sign job: the step that signs the installer. The dash line may be
    # written with more than one space after it ("-   name:"), the way a re-indented step reads.
    $stepStarts = @()
    for ($i = $first; $i -le $last; $i++) {
        if ($lines[$i] -match '^ {6}-\s+name: Sign the installer for the updater\s*$') { $stepStarts += $i }
    }
    if ($stepStarts.Count -ne 1) {
        return @("the sign step was found $($stepStarts.Count) times in the sign job, not exactly once: the guard does not know which step may name the secret")
    }
    $stepFirst = $stepStarts[0]
    $stepLast = $last
    for ($i = $stepFirst + 1; $i -le $last; $i++) {
        # The step runs to the next step of the job.
        if ($lines[$i] -match '^ {6}- ') { $stepLast = $i - 1; break }
    }
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($i -ge $stepFirst -and $i -le $stepLast) {
            # Inside the sign step: only a dotted name is allowed.
            if ($lines[$i] -match '(?i)secrets(?!\s*\.[A-Za-z_])') {
                $found += "line $($i + 1) writes the secrets context without a name inside the sign step: [$($lines[$i].Trim())]"
            }
            continue
        }
        if ($lines[$i] -match '(?i)secrets') {
            $found += "line $($i + 1) writes the secrets context outside the sign step: [$($lines[$i].Trim())]"
        }
    }
    return $found
}

# A copy of a workflow's text with the sign job's permissions block replaced. The block is found by
# the lines that name the job, so the build job's own block is not touched. An empty block removes
# the key and everything under it.
function Set-SignPermissions {
    param([string]$Text, [string]$Block)
    $anchor = "  sign:`n    needs: build`n    runs-on: windows-latest`n    timeout-minutes: 10`n    environment: release`n    permissions:`n      contents: read`n"
    if (-not $Text.Contains($anchor)) { throw 'the sign job has no permissions block to replace' }
    return $Text.Replace($anchor, "  sign:`n    needs: build`n    runs-on: windows-latest`n    timeout-minutes: 10`n    environment: release`n" + $Block)
}

# A copy of a workflow's text with the top-level permissions block replaced.
function Set-TopPermissions {
    param([string]$Text, [string]$Block)
    $anchor = "permissions:`n  contents: read`n"
    if (-not $Text.Contains($anchor)) { throw 'the workflow has no top-level permissions block' }
    return $Text.Replace($anchor, $Block)
}

# A copy of a workflow's text with one step re-indented: the "- " of its dash line becomes "-   "
# and every line of the step moves two spaces right. A step written that way holds its keys at
# column 10, and the guard has to read the step there.
function Set-StepIndent {
    param([string]$Text, [string]$Marker)
    $out = @()
    $inStep = $false
    foreach ($line in ($Text -split "`n")) {
        if ((-not $inStep) -and $line -match '^ {6}- (.+)$' -and $Matches[1] -like "*$Marker*") {
            $inStep = $true
            $out += "      -   $($Matches[1])"
            continue
        }
        if ($inStep) {
            if ($line -match '^ {6}- ') { $inStep = $false; $out += $line; continue }
            if ($line.Trim() -eq '') { $out += $line; continue }
            $out += "  $line"
            continue
        }
        $out += $line
    }
    return ($out -join "`n")
}

# Runs a shell script with Git for Windows' bash, the way GitHub runs a bash step by default:
# --noprofile --norc -eo pipefail. The publish job runs on ubuntu-latest, not Windows, so this is a
# proxy for it (the same bash, the same flags, a different OS); the real run is the CI release. Bounded:
# a hung run is killed and fails.
function Invoke-RunnerBash {
    param([string]$WorkDir, [string]$ScriptName)
    $bash = Join-Path $env:ProgramFiles 'Git\bin\bash.exe'
    if (-not (Test-Path -LiteralPath $bash)) { throw "Git bash is missing at [$bash]: the publish job's bash step is tested with it here as a proxy for ubuntu-latest, so this test cannot pass without it" }
    $out = Join-Path $WorkDir 'out.txt'
    $err = Join-Path $WorkDir 'err.txt'
    $p = Start-Process -FilePath $bash -ArgumentList @('--noprofile', '--norc', '-eo', 'pipefail', $ScriptName) -WorkingDirectory $WorkDir -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle
    if (-not $p.WaitForExit(30000)) {
        try { $p.Kill() } catch { }
        throw "bash ran longer than 30 seconds on $ScriptName and was killed"
    }
    return @{ Exit = $p.ExitCode; Out = (Get-Content -LiteralPath $out -Raw); Err = (Get-Content -LiteralPath $err -Raw) }
}

# tools/make-update-manifest.ps1 on a temp CHANGELOG and signature file: no network, no signing key.
# CANVAS_RGB_MANIFEST_SCRIPT points the suite at another copy of the script, so the same tests can
# run against an older one: a test that only passes on the new script is the proof the fix is needed.
$script = if ($env:CANVAS_RGB_MANIFEST_SCRIPT) { $env:CANVAS_RGB_MANIFEST_SCRIPT } else { Join-Path $PSScriptRoot '..\..\tools\make-update-manifest.ps1' }
# The release job runs the script under pwsh; this PC has only Windows PowerShell 5.1. Use pwsh when it
# is there, and say which one ran.
$ps = if (Get-Command pwsh -ErrorAction SilentlyContinue) { 'pwsh' } else { 'powershell.exe' }
Write-Host "script runs under: $ps"
Test-Case 'when pwsh is on PATH the suite runs the script under pwsh' {
    $onPath = [bool](Get-Command pwsh -ErrorAction SilentlyContinue)
    Assert-True (-not $onPath -or $ps -eq 'pwsh') "pwsh is on PATH but the suite chose [$ps]"
}
Test-Case 'the script is run by the PowerShell this suite says it is' {
    # The child prints its own major version; pwsh must be 7 or later, Windows PowerShell is 5.
    $major = [int]((& $ps -NoProfile -Command '$PSVersionTable.PSVersion.Major' | Out-String).Trim())
    if ($ps -eq 'pwsh') { Assert-True ($major -ge 7) "pwsh reported major version $major, expected 7 or later" }
    else { Assert-Equal $major 5 'powershell.exe is Windows PowerShell 5' }
    Write-Host "      child PowerShell major version: $major"
}
$dir = Join-Path ([System.IO.Path]::GetTempPath()) ("canvas-rgb-manifest-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
try {
    $changelog = Join-Path $dir 'CHANGELOG.md'
    $text = @(
        '# Changelog', '',
        '## [Unreleased]', '', '### Added', '', '- Not released yet.', '',
        '## [0.1.1] - 2026-11-02', '', '### Added', '', '- Updates install themselves. (#21)', '',
        '### Fixed', '', '- A fix with "quotes" and <angle> brackets & more.', '',
        '## [0.1.0] - 2026-10-29', '', 'The first release.', '',
        '[Unreleased]: https://example.invalid/compare',
        '[0.1.0]: https://example.invalid/tag'
    ) -join "`n"
    [System.IO.File]::WriteAllText($changelog, $text, (New-Object System.Text.UTF8Encoding($false)))
    $sig = Join-Path $dir 'setup.exe.sig'
    [System.IO.File]::WriteAllText($sig, "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZw==`r`n")

    function Invoke-Make {
        param([string]$Out, [string]$NotesFile = '')
        $cmd = @('-NoProfile', '-File', $script, '-Version', '0.1.1', '-SigFile', $sig, '-ChangelogFile', $changelog, '-OutFile', $Out, '-PubDate', '2026-11-02T10:00:00Z')
        if ($NotesFile) { $cmd += @('-NotesFile', $NotesFile) }
        & $ps @cmd 2>&1 | Out-String
    }

    # The script on a changelog made of these lines: its exit code, its own stderr (the caller's command
    # line is not in it), the notes file and the manifest.
    function Invoke-Changelog {
        param([string[]]$Lines, [string]$Version = '0.1.1', [string]$Name)
        $ErrorActionPreference = 'Continue'
        $cl = Join-Path $dir "$Name-CHANGELOG.md"
        [System.IO.File]::WriteAllText($cl, ($Lines -join "`n"), (New-Object System.Text.UTF8Encoding($false)))
        $o = Join-Path $dir "$Name.json"
        $n = Join-Path $dir "$Name-notes.md"
        Remove-Item -LiteralPath $o, $n -ErrorAction SilentlyContinue
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$script`"", '-Version', $Version, '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$cl`"", '-OutFile', "`"$o`"", '-NotesFile', "`"$n`"") -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir "$Name.out") -RedirectStandardError (Join-Path $dir "$Name.err")
        $m = Get-Content -LiteralPath (Join-Path $dir "$Name.err") -Raw
        $text = $null
        if (Test-Path -LiteralPath $n) { $text = [System.IO.File]::ReadAllText($n) }
        return @{ Exit = $p.ExitCode; Err = "$m"; NotesText = $text }
    }

    Test-Case 'manifest: version, notes, pub_date and the windows-x86_64 entry' {
        $out = Join-Path $dir 'latest.json'
        Invoke-Make -Out $out | Out-Null
        Assert-True (Test-Path -LiteralPath $out) 'latest.json written'
        $m = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
        Assert-Equal $m.version '0.1.1'
        Assert-Equal $m.pub_date '2026-11-02T10:00:00Z'
        $p = $m.platforms.'windows-x86_64'
        Assert-Equal $p.signature 'dW50cnVzdGVkIGNvbW1lbnQ6IHNpZw==' 'signature is the .sig contents, trimmed'
        Assert-Equal $p.url 'https://github.com/iAmChumby/canvas-rgb/releases/download/v0.1.1/canvas-rgb-setup-0.1.1.exe'
        Assert-Equal (@($m.platforms.PSObject.Properties).Count) 1 'one platform'
    }
    Test-Case 'manifest: notes are exactly the version section, nothing from its neighbours' {
        $m = Get-Content -LiteralPath (Join-Path $dir 'latest.json') -Raw | ConvertFrom-Json
        Assert-True $m.notes.StartsWith('### Added') 'starts at the first heading under the version'
        Assert-True $m.notes.Contains('Updates install themselves. (#21)') 'has the added line'
        Assert-True $m.notes.Contains('"quotes" and <angle> brackets & more.') 'special characters survive'
        Assert-True (-not $m.notes.Contains('Not released yet')) 'no [Unreleased] text'
        Assert-True (-not $m.notes.Contains('The first release')) 'no 0.1.0 text'
        Assert-True (-not $m.notes.Contains('## [')) 'no version heading'
        Assert-True (-not $m.notes.Contains('example.invalid')) 'no compare links'
    }
    Test-Case 'manifest: the file is UTF-8 without a BOM and ends with a newline' {
        $bytes = [System.IO.File]::ReadAllBytes((Join-Path $dir 'latest.json'))
        Assert-True (-not ($bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB)) 'no BOM'
        Assert-Equal $bytes[$bytes.Length - 1] 10
    }
    Test-Case 'manifest: a version with no changelog section fails and writes nothing' {
        $ErrorActionPreference = 'Continue'  # a failing script writes to stderr; the exit code is what is checked
        $out = Join-Path $dir 'none.json'
        # The child's own stderr, and nothing else: the call's own arguments would answer the
        # question on their own, so the version in them proves nothing.
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$script`"", '-Version', '0.9.9', '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$changelog`"", '-OutFile', "`"$out`"") -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'none.out') -RedirectStandardError (Join-Path $dir 'none.err')
        Assert-True ($p.ExitCode -ne 0) 'non-zero exit'
        $msg = Get-Content -LiteralPath (Join-Path $dir 'none.err') -Raw
        Assert-True ($msg -match "no '## \[0\.9\.9\]") "the script's own message names the missing version: $msg"
        Assert-True ($msg -notmatch '-Version') 'the capture is the script output, not the caller command line'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no file'
    }
    Test-Case 'manifest: a pre-release version, a non-https url and an empty signature are refused' {
        $ErrorActionPreference = 'Continue'  # a failing script writes to stderr; the exit code is what is checked
        $out = Join-Path $dir 'bad.json'
        & $ps -NoProfile -File $script -Version 0.2.0-beta.1 -SigFile $sig -ChangelogFile $changelog -OutFile $out 2>&1 | Out-Null
        Assert-True ($LASTEXITCODE -ne 0) 'pre-release refused'
        & $ps -NoProfile -File $script -Version 0.1.1 -SigFile $sig -ChangelogFile $changelog -OutFile $out -Url 'http://github.com/x.exe' 2>&1 | Out-Null
        Assert-True ($LASTEXITCODE -ne 0) 'http refused'
        $empty = Join-Path $dir 'empty.sig'
        [System.IO.File]::WriteAllText($empty, "`n")
        & $ps -NoProfile -File $script -Version 0.1.1 -SigFile $empty -ChangelogFile $changelog -OutFile $out 2>&1 | Out-Null
        Assert-True ($LASTEXITCODE -ne 0) 'empty signature refused'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no file'
    }
    Test-Case 'manifest: an empty section (heading straight into the next heading) is refused' {
        $ErrorActionPreference = 'Continue'
        $empty = Join-Path $dir 'EMPTY-CHANGELOG.md'
        [System.IO.File]::WriteAllText($empty, (@('# Changelog', '', '## [0.2.0] - 2026-11-03', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- x', '') -join "`n"))
        $out = Join-Path $dir 'empty.json'
        $msg = & $ps -NoProfile -File $script -Version 0.2.0 -SigFile $sig -ChangelogFile $empty -OutFile $out 2>&1 | Out-String
        Assert-True ($LASTEXITCODE -ne 0) 'non-zero exit'
        Assert-True ($msg -match 'empty') "says the section is empty: $msg"
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no file'
    }
    Test-Case 'manifest: the real CHANGELOG.md has a 0.1.0 section the script can read' {
        $real = Join-Path $PSScriptRoot '..\..\CHANGELOG.md'
        $out = Join-Path $dir 'real.json'
        & $ps -NoProfile -File $script -Version 0.1.0 -SigFile $sig -ChangelogFile $real -OutFile $out 2>&1 | Out-Null
        Assert-Equal $LASTEXITCODE 0
        $m = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
        Assert-True $m.notes.Contains('Fourteen built-in effects') 'real notes'
    }
    Test-Case 'release workflow: the key lives only in the sign job, which installs a lockfile-pinned CLI' {
        $info = Get-WorkflowJobs $workflowPath
        $wf = $info.Text
        $jobs = $info.Jobs
        Assert-True ($jobs.ContainsKey('build') -and $jobs.ContainsKey('sign') -and $jobs.ContainsKey('publish')) 'build, sign and publish jobs'
        # The key is read once in the whole file, in the sign job.
        Assert-Equal @([regex]::Matches($wf, 'UPDATE_SIGNING_KEY')).Count 2 'UPDATE_SIGNING_KEY: the env line and an error message'
        Assert-Equal @([regex]::Matches($wf, 'secrets\.')).Count 1 'the key is the only secret the workflow reads'
        Assert-True ($jobs['sign'].Contains('secrets.UPDATE_SIGNING_KEY')) 'key read in the sign job'
        # The key is an environment secret, and the sign job names the environment (#234). The tag rule
        # on it is a repository setting; the job's line is what the file can prove.
        Assert-True ($jobs['sign'] -match '(?m)^    environment: release\s*$') 'the sign job runs in the release environment'
        Assert-True (-not $jobs['build'].Contains('UPDATE_SIGNING_KEY') -and -not $jobs['build'].Contains('TAURI_SIGNING')) 'build job never sees the key'
        Assert-True (-not $jobs['publish'].Contains('UPDATE_SIGNING_KEY') -and -not $jobs['publish'].Contains('TAURI_SIGNING')) 'publish job never sees the key'
        Assert-True (-not $jobs['dispatch-site'].Contains('UPDATE_SIGNING_KEY')) 'the dispatch job never sees the key'
        Assert-True (-not $jobs['build'].Contains('signer sign')) 'build job does not sign'
        Assert-True ($wf -notmatch '(?m)^\s*(?:- )?run:.*\bnpx\b' -and $wf -notmatch '(?m)^\s+npx\b') 'no npx anywhere'
        # Sign job: no project build, a locked install without lifecycle scripts, the key in one step only.
        $sign = $jobs['sign']
        Assert-True ($sign -match '(?m)^    needs: build\s*$') 'sign needs build'
        Assert-True ($sign -match '(?m)^    timeout-minutes:\s*\d+') 'the sign job has a timeout-minutes'
        Assert-True ($sign -match '(?ms)permissions:\s*\r?\n\s+contents: read') 'sign job is read-only'
        Assert-True ($sign.Contains('npm ci --ignore-scripts --prefix tools/signer')) 'locked, script-free install from tools/signer'
        Assert-True ($sign -notmatch 'cargo|npm run|build-installer|working-directory: app') 'sign job runs no project build'
        Assert-True ($sign -match 'tools/signer/node_modules/\.bin/tauri\.cmd" signer sign[^\r\n]*--app-version') 'signature carries the version, from the installed .bin'
        $step = $sign.Substring($sign.IndexOf('name: Sign the installer for the updater'))
        $step = $step.Substring(0, $step.IndexOf('name: Write latest.json'))
        Assert-True ($step -match 'timeout-minutes:\s*\d+') 'the signing step has a timeout-minutes'
        Assert-True ($step.Contains('secrets.UPDATE_SIGNING_KEY')) 'key from the secret, in the signing step'
        Assert-Equal @([regex]::Matches($sign, 'secrets\.UPDATE_SIGNING_KEY')).Count 1 'key in exactly one step'
        Assert-True ($step.Contains('TAURI_SIGNING_PRIVATE_KEY_PASSWORD')) 'the password comes from the environment'
        Assert-True ($step -notmatch 'signer sign[^\r\n]*\s(-p|--password|-f|--private-key-path)\s') 'no -p / -f arguments on the command line'
        Assert-True ($sign.Contains('Get-FileHash') -and $sign.Contains('.sha256')) 'the exe is checked against its .sha256 before signing'
        Assert-True ($sign.Contains('tools/make-update-manifest.ps1')) 'manifest script'
        Assert-True ($sign.Contains('dist/latest.json') -and $sign.Contains('dist/canvas-rgb-setup-*.exe.sig')) 'sign job uploads latest.json and the .sig'
        # The lockfile pins the CLI exactly and carries integrity hashes.
        $dir2 = Join-Path $PSScriptRoot '..\..\tools\signer'
        $pkg = Get-Content -LiteralPath (Join-Path $dir2 'package.json') -Raw | ConvertFrom-Json
        Assert-Equal $pkg.dependencies.'@tauri-apps/cli' '2.13.1' 'package.json pins the CLI exactly'
        # (Regex, not ConvertFrom-Json: Windows PowerShell 5.1 cannot read the lockfile's "" root key.)
        $lock = Get-Content -LiteralPath (Join-Path $dir2 'package-lock.json') -Raw
        Assert-True ($lock -match '(?s)"node_modules/@tauri-apps/cli": \{\s*"version": "2\.13\.1",\s*"resolved": "https://registry\.npmjs\.org/[^"]+",\s*"integrity": "sha512-') 'lockfile resolves the CLI to 2.13.1 with an integrity hash'
        # Publish gets both artifacts and uploads the same four files.
        Assert-True ($jobs['publish'] -match 'needs: \[build, sign\]') 'publish needs build and sign'
        Assert-True ($jobs['publish'].Contains('name: signature') -and $jobs['publish'].Contains('name: installer')) 'publish downloads both artifacts'
        # The site's build is started by a job of its own, after the release, at main (#189, #432):
        # pages.yml deploys in the github-pages environment, whose policy allows main alone.
        Assert-True ($jobs['dispatch-site'] -match 'needs: publish') 'the dispatch job runs after the publish job'
        Assert-True ($jobs['dispatch-site'] -match '(?m)^      actions: write') 'the dispatch job holds actions: write'
        Assert-True (-not ($jobs['publish'] -match '(?m)^      actions:')) 'the publish job holds no actions permission'
        Assert-True ($jobs['dispatch-site'] -match 'gh workflow run pages\.yml --ref main') 'the site is built at main, the ref the github-pages environment allows'
        foreach ($f in 'dist/canvas-rgb-setup-*.exe', 'dist/canvas-rgb-setup-*.exe.sha256', 'dist/canvas-rgb-setup-*.exe.sig', 'dist/latest.json') {
            Assert-True ($jobs['publish'].Contains($f)) "publish uploads $f"
        }
    }

    Test-Case 'notes: the notes file is the version section, exactly, and is latest.json''s notes' {
        $out = Join-Path $dir 'notes-latest.json'
        $notes = Join-Path $dir 'release-notes.md'
        Invoke-Make -Out $out -NotesFile $notes | Out-Null
        Assert-Equal $LASTEXITCODE 0
        Assert-True (Test-Path -LiteralPath $notes) 'notes file written'
        $text = [System.IO.File]::ReadAllText($notes)
        $body = if ($text.EndsWith("`n")) { $text.Substring(0, $text.Length - 1) } else { $text }
        $expected = @(
            '### Added', '',
            '- Updates install themselves. (#21)', '',
            '### Fixed', '',
            '- A fix with "quotes" and <angle> brackets & more.'
        ) -join "`n"
        Assert-Equal $body $expected 'the notes file is the section, line for line'
        Assert-True ($text.EndsWith("`n")) 'ends with a newline'
        Assert-True (-not $text.EndsWith("`n`n")) 'ends with exactly one newline'
        $bytes = [System.IO.File]::ReadAllBytes($notes)
        Assert-True (-not ($bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB)) 'no BOM'
        $m = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
        Assert-Equal $m.notes $expected 'latest.json carries the same notes'
        Assert-Equal $text ($m.notes + "`n") 'the file is the notes and a newline'
    }
    Test-Case 'notes: the last section stops before the compare links' {
        $out = Join-Path $dir 'last-latest.json'
        $notes = Join-Path $dir 'last-notes.md'
        & $ps -NoProfile -File $script -Version 0.1.0 -SigFile $sig -ChangelogFile $changelog -OutFile $out -NotesFile $notes -PubDate '2026-11-02T10:00:00Z' 2>&1 | Out-Null
        Assert-Equal $LASTEXITCODE 0
        $text = [System.IO.File]::ReadAllText($notes)
        Assert-True (-not $text.Contains('example.invalid')) 'no compare link in the notes'
        Assert-True (-not $text.Contains('[0.1.0]:')) 'no link definition in the notes'
        Assert-True (-not $text.Contains('[Unreleased]:')) 'no link definition in the notes'
        $m = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
        Assert-Equal $m.notes 'The first release.'
        Assert-Equal $text ($m.notes + "`n") 'the file is the notes and a newline'
    }
    Test-Case 'notes: the real CHANGELOG''s last section stops before the compare links too' {
        $real = Join-Path $PSScriptRoot '..\..\CHANGELOG.md'
        $out = Join-Path $dir 'real-last.json'
        $notes = Join-Path $dir 'real-last-notes.md'
        & $ps -NoProfile -File $script -Version 0.1.0 -SigFile $sig -ChangelogFile $real -OutFile $out -NotesFile $notes -PubDate '2026-11-02T10:00:00Z' 2>&1 | Out-Null
        Assert-Equal $LASTEXITCODE 0
        $text = [System.IO.File]::ReadAllText($notes)
        Assert-True (-not $text.Contains('https://github.com')) 'no compare link in the notes'
        Assert-True (-not $text.Contains('[0.1.0]:')) 'no link definition in the notes'
        $m = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
        Assert-True $m.notes.Contains('Fourteen built-in effects') 'the real section'
        Assert-Equal $text ($m.notes + "`n") 'the file is the notes and a newline'
    }
    Test-Case 'notes: a version with no changelog section fails and writes no notes file' {
        $ErrorActionPreference = 'Continue'  # a failing script writes to stderr; the exit code is what is checked
        $out = Join-Path $dir 'missing.json'
        $notes = Join-Path $dir 'missing-notes.md'
        # The child's own stderr, and nothing else: the call's own arguments would answer the
        # question on their own, so the version in them proves nothing.
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$script`"", '-Version', '0.9.9', '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$changelog`"", '-OutFile', "`"$out`"", '-NotesFile', "`"$notes`"") -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'missing.out') -RedirectStandardError (Join-Path $dir 'missing.err')
        Assert-True ($p.ExitCode -ne 0) 'non-zero exit'
        $msg = Get-Content -LiteralPath (Join-Path $dir 'missing.err') -Raw
        Assert-True ($msg -match "no '## \[0\.9\.9\]") "the script's own message names the missing version: $msg"
        Assert-True ($msg -notmatch '-Version') 'the capture is the script output, not the caller command line'
        Assert-True (-not (Test-Path -LiteralPath $notes)) 'no notes file'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no manifest'
    }
    Test-Case 'notes: without -NotesFile no notes file appears and latest.json is unchanged' {
        $outDir = Join-Path $dir 'no-notes'
        New-Item -ItemType Directory -Path $outDir | Out-Null
        $out = Join-Path $outDir 'latest.json'
        Invoke-Make -Out $out | Out-Null
        Assert-Equal $LASTEXITCODE 0
        Assert-Equal $(@(Get-ChildItem -LiteralPath $outDir -File).Count) 1 'only latest.json was written'
        Assert-Equal $(@(Get-ChildItem -LiteralPath $outDir -Filter '*.md' -File).Count) 0 'no notes file'
        # The same run with -NotesFile must not change the manifest.
        $out2 = Join-Path $outDir 'latest-with-notes.json'
        $notes = Join-Path $outDir 'release-notes.md'
        Invoke-Make -Out $out2 -NotesFile $notes | Out-Null
        Assert-Equal $LASTEXITCODE 0
        $a = [System.IO.File]::ReadAllBytes($out)
        $b = [System.IO.File]::ReadAllBytes($out2)
        Assert-Equal $a.Length $b.Length 'the same length'
        Assert-Equal ([Convert]::ToBase64String($a)) ([Convert]::ToBase64String($b)) 'byte-identical manifests'
    }
    Test-Case 'notes: a heading that is not a version heading inside the section fails, naming the line' {
        $ErrorActionPreference = 'Continue'
        $bad = Join-Path $dir 'SUBHEADING-CHANGELOG.md'
        $text = @(
            '# Changelog', '',
            '## [0.1.1] - 2026-11-02', '',
            '### Added', '', '- Something.', '',
            '## [sub]', '', 'More text.', '',
            '## [0.1.0] - 2026-10-29', '', '- Old.', '',
            '[0.1.0]: https://example.invalid/tag'
        ) -join "`n"
        [System.IO.File]::WriteAllText($bad, $text, (New-Object System.Text.UTF8Encoding($false)))
        $out = Join-Path $dir 'sub.json'
        $notes = Join-Path $dir 'sub-notes.md'
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$script`"", '-Version', '0.1.1', '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$bad`"", '-OutFile', "`"$out`"", '-NotesFile', "`"$notes`"") -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'sub.out') -RedirectStandardError (Join-Path $dir 'sub.err')
        Assert-True ($p.ExitCode -ne 0) 'non-zero exit'
        $msg = Get-Content -LiteralPath (Join-Path $dir 'sub.err') -Raw
        Assert-True ($msg -match 'line 9') "the message names the line: $msg"
        Assert-True ($msg -match 'not a version heading') 'the message says what is wrong'
        Assert-True (-not (Test-Path -LiteralPath $notes)) 'no notes file'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no manifest'
    }
    Test-Case 'notes: a link definition inside the section fails, naming the line' {
        $ErrorActionPreference = 'Continue'
        $bad = Join-Path $dir 'LINK-CHANGELOG.md'
        $text = @(
            '# Changelog', '',
            '## [0.1.1] - 2026-11-02', '',
            '### Added', '', '- Something.', '',
            '[0.1.1]: https://example.invalid/ref', '',
            '## [0.1.0] - 2026-10-29', '', '- Old.', '',
            '[0.1.0]: https://example.invalid/tag'
        ) -join "`n"
        [System.IO.File]::WriteAllText($bad, $text, (New-Object System.Text.UTF8Encoding($false)))
        $out = Join-Path $dir 'link.json'
        $notes = Join-Path $dir 'link-notes.md'
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$script`"", '-Version', '0.1.1', '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$bad`"", '-OutFile', "`"$out`"", '-NotesFile', "`"$notes`"") -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'link.out') -RedirectStandardError (Join-Path $dir 'link.err')
        Assert-True ($p.ExitCode -ne 0) 'non-zero exit'
        $msg = Get-Content -LiteralPath (Join-Path $dir 'link.err') -Raw
        Assert-True ($msg -match 'line 9') "the message names the line: $msg"
        Assert-True ($msg -match 'link definition inside the section') 'the message says what is wrong'
        Assert-True (-not (Test-Path -LiteralPath $notes)) 'no notes file'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no manifest'
    }
    Test-Case 'notes: a link definition at the end of the file that names no version fails' {
        $ErrorActionPreference = 'Continue'
        $bad = Join-Path $dir 'LASTLINK-CHANGELOG.md'
        $text = @(
            '# Changelog', '',
            '## [0.1.1] - 2026-11-02', '',
            '### Added', '', '- Something.', '',
            '[ref]: https://example.invalid/ref'
        ) -join "`n"
        [System.IO.File]::WriteAllText($bad, $text, (New-Object System.Text.UTF8Encoding($false)))
        $out = Join-Path $dir 'lastlink.json'
        $notes = Join-Path $dir 'lastlink-notes.md'
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$script`"", '-Version', '0.1.1', '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$bad`"", '-OutFile', "`"$out`"", '-NotesFile', "`"$notes`"") -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'lastlink.out') -RedirectStandardError (Join-Path $dir 'lastlink.err')
        Assert-True ($p.ExitCode -ne 0) 'non-zero exit'
        $msg = Get-Content -LiteralPath (Join-Path $dir 'lastlink.err') -Raw
        Assert-True ($msg -match 'line 9') "the message names the line: $msg"
        Assert-True ($msg -match 'not a version link') 'the message says what is wrong'
        Assert-True (-not (Test-Path -LiteralPath $notes)) 'no notes file'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no manifest'
    }
    Test-Case 'notes: a section with an em dash and an accent round-trips byte-exact' {
        $emdash = [char]0x2014
        $accent = [char]0xE9
        $utf8Changelog = Join-Path $dir 'UTF8-CHANGELOG.md'
        $text = @(
            '# Changelog', '',
            '## [0.3.0] - 2026-11-05', '',
            '### Added', '',
            "- An em dash $emdash and an accent $accent.", '',
            '[0.3.0]: https://example.invalid/tag'
        ) -join "`n"
        [System.IO.File]::WriteAllText($utf8Changelog, $text, (New-Object System.Text.UTF8Encoding($false)))
        $out = Join-Path $dir 'utf8-latest.json'
        $notes = Join-Path $dir 'utf8-notes.md'
        & $ps -NoProfile -File $script -Version 0.3.0 -SigFile $sig -ChangelogFile $utf8Changelog -OutFile $out -NotesFile $notes -PubDate '2026-11-05T10:00:00Z' 2>&1 | Out-Null
        Assert-Equal $LASTEXITCODE 0
        $expected = @('### Added', '', "- An em dash $emdash and an accent $accent.") -join "`n"
        # The notes file is the section, byte for byte.
        Assert-Equal ([Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($expected + "`n"))) ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes($notes))) 'the notes file is the section, byte for byte'
        # And latest.json carries the same characters.
        $m = Get-Content -LiteralPath $out -Encoding UTF8 -Raw | ConvertFrom-Json
        Assert-Equal ([Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($expected))) ([Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($m.notes))) 'latest.json carries the same notes'
        $hex = (([System.IO.File]::ReadAllBytes($out)) | ForEach-Object { $_.ToString('x2') }) -join ' '
        Assert-True ($hex -match 'e2 80 94') 'the em dash is UTF-8 in latest.json'
        Assert-True ($hex -match 'c3 a9') 'the accent is UTF-8 in latest.json'
    }
    Test-Case 'notes: a stray level-1 or level-2 heading inside the section fails, naming the line' {
        foreach ($h in '# Stray', '## Notes', '## Known issues', '## Unreleased') {
            $r = Invoke-Changelog -Name 'stray' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- Something.', '', $h, '', 'More text.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
            Assert-True ($r.Exit -ne 0) "[$h] gives a non-zero exit"
            Assert-True ($r.Err -match 'line 9') "[$h]: the message names line 9: $($r.Err)"
            Assert-True ($r.Err.Contains("'$h'")) "[$h]: the message quotes the line: $($r.Err)"
            Assert-True ($r.Err -match 'not a version heading') "[$h]: the message says what is wrong"
            Assert-True ($null -eq $r.NotesText) "[$h]: no notes file"
        }
    }
    Test-Case 'notes: a ### subheading inside the section stays allowed' {
        $r = Invoke-Changelog -Name 'sub3' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- A.', '', '### Fixed', '', '- B.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.NotesText "### Added`n`n- A.`n`n### Fixed`n`n- B.`n" 'both subheadings are in the notes'
    }
    Test-Case 'notes: a second heading for the same version fails instead of cutting the notes' {
        $r = Invoke-Changelog -Name 'dup' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- First half.', '', '## [0.1.1] - 2026-11-03', '', '- Second half.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
        Assert-True ($r.Exit -ne 0) 'non-zero exit'
        Assert-True ($r.Err -match 'line 9') "the message names line 9: $($r.Err)"
        Assert-True ($r.Err -match 'second heading for 0\.1\.1') "the message says what is wrong: $($r.Err)"
        Assert-True ($null -eq $r.NotesText) 'no notes file'
    }
    Test-Case 'notes: a pre-release heading ends the section, and a pre-release link label is a version link' {
        $r = Invoke-Changelog -Name 'pre' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- A.', '', '## [0.2.0-beta.1] - 2026-11-03', '', '- Beta only.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.2.0-rc.1]: https://example.invalid/rc', '[0.1.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.NotesText "### Added`n`n- A.`n" 'the section stops at the pre-release heading'
        $r2 = Invoke-Changelog -Name 'pre-last' -Version '0.1.0' -Lines @('# Changelog', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.2.0-rc.1]: https://example.invalid/rc', '[0.1.0]: https://example.invalid/tag')
        Assert-Equal $r2.Exit 0 "exit with an rc link label in the compare block: $($r2.Err)"
        Assert-Equal $r2.NotesText "- Old.`n" 'the compare block ends the last section'
    }
    Test-Case 'notes: [Unreleased] as a heading below the section ends it' {
        $r = Invoke-Changelog -Name 'unrel-end' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- Released.', '', '## [Unreleased]', '', '- Not released yet.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[Unreleased]: https://example.invalid/compare', '[0.1.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.NotesText "### Added`n`n- Released.`n" 'the section stops at ## [Unreleased]'
    }
    Test-Case 'notes: link definitions with no space are accepted, labels are anchored and case-sensitive' {
        $r = Invoke-Changelog -Name 'nospace' -Version '0.1.0' -Lines @('# Changelog', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[Unreleased]:https://example.invalid/compare', '[0.1.0]:https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "[x]:url with no space ends the section: $($r.Err)"
        Assert-Equal $r.NotesText "- Old.`n" 'no link definition in the notes'
        foreach ($label in 'Unreleased-x', 'unreleased', '0.1.0x', 'v0.1.0') {
            $r = Invoke-Changelog -Name 'badlabel' -Version '0.1.0' -Lines @('# Changelog', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', "[$label]: https://example.invalid/x")
            Assert-True ($r.Exit -ne 0) "[$label] is not a version link: non-zero exit"
            Assert-True ($r.Err -match 'line 7') "[$label]: the message names line 7: $($r.Err)"
            Assert-True ($r.Err -match 'not a version link') "[$label]: the message says what is wrong"
        }
        $r = Invoke-Changelog -Name 'lowerhead' -Version '0.1.1' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- A.', '', '## [unreleased]', '', '- B.')
        Assert-True ($r.Exit -ne 0) 'a lower-case ## [unreleased] heading is not a version heading'
        Assert-True ($r.Err -match 'not a version heading') "the message says what is wrong: $($r.Err)"
    }
    Test-Case 'notes: headings and link definitions indented by 1-3 spaces are still headings and links' {
        # An indented version heading ends the section, like a column-0 one.
        foreach ($pad in ' ', '  ', '   ') {
            $r = Invoke-Changelog -Name 'indent-end' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-02', '', '### Added', '', '- New.', '', "$pad## [0.1.1] - 2026-10-29", '', '- Old.', '', '[0.1.1]: https://example.invalid/tag')
            Assert-Equal $r.Exit 0 "[$pad## [0.1.1]] exit: $($r.Err)"
            Assert-Equal $r.NotesText "### Added`n`n- New.`n" "[$pad## [0.1.1]] the section stops at the indented heading"
        }
        # The section's own heading may be indented.
        $r = Invoke-Changelog -Name 'indent-start' -Version '0.2.0' -Lines @('# Changelog', '', '  ## [0.2.0] - 2026-11-02', '', '- New.', '', '[0.2.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "an indented start heading is found: $($r.Err)"
        Assert-Equal $r.NotesText "- New.`n" 'the notes of the indented start heading'
        # An indented stray heading and an indented second heading for the same version throw.
        foreach ($h in '  ## Notes', ' # Stray', '   ## [0.2.0] - 2026-11-03') {
            $r = Invoke-Changelog -Name 'indent-stray' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-02', '', '- New.', '', $h, '', 'More.', '', '## [0.1.1] - 2026-10-29', '', '- Old.')
            Assert-True ($r.Exit -ne 0) "[$h] gives a non-zero exit"
            Assert-True ($r.Err -match 'line 7') "[$h]: the message names line 7: $($r.Err)"
            Assert-True ($null -eq $r.NotesText) "[$h]: no notes file"
        }
        # An indented link definition inside the section throws; indented compare links at the end are accepted.
        $r = Invoke-Changelog -Name 'indent-link' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-02', '', '- New.', '', '  [ref]: https://example.invalid/ref', '', '- More.', '', '## [0.1.1] - 2026-10-29', '', '- Old.')
        Assert-True ($r.Exit -ne 0) 'an indented link definition inside the section fails'
        Assert-True ($r.Err -match 'line 7') "the message names line 7: $($r.Err)"
        $r = Invoke-Changelog -Name 'indent-links' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-02', '', '- New.', '', '  [Unreleased]: https://example.invalid/compare', ' [0.2.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "indented compare links end the section: $($r.Err)"
        Assert-Equal $r.NotesText "- New.`n" 'no link definition in the notes'
        # An indented ### subheading stays allowed, and four spaces is a code block: content, not a heading.
        $r = Invoke-Changelog -Name 'indent-sub' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-02', '', '  ### Added', '', '- New.', '', '    ## [0.1.1] - 2026-10-29', '', '- Old.')
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-True ($r.NotesText.Contains('### Added') -and $r.NotesText.Contains('    ## [0.1.1] - 2026-10-29')) 'an indented ### and a 4-space line are notes text'
    }
    Test-Case 'notes: an invalid compare-link label after a valid one at the end of the file fails' {
        $r = Invoke-Changelog -Name 'later-bad' -Version '0.1.1' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- A.', '', '[Unreleased]: https://example.invalid/compare', '[ref]: https://example.invalid/ref')
        Assert-True ($r.Exit -ne 0) 'non-zero exit'
        Assert-True ($r.Err -match 'line 8') "the message names line 8: $($r.Err)"
        Assert-True ($r.Err -match 'not a version link') "the message says what is wrong: $($r.Err)"
        Assert-True ($null -eq $r.NotesText) 'no notes file'
    }
    Test-Case 'notes: with no -ChangelogFile the script reads CHANGELOG.md next to its tools folder' {
        # A temp copy of the repo layout: <root>\tools\make-update-manifest.ps1 and <root>\CHANGELOG.md.
        # Windows PowerShell 5.1 leaves $PSScriptRoot empty in a param default, so this fails there if the default sits in the param block.
        $ErrorActionPreference = 'Continue'
        $root = Join-Path $dir 'repo-layout'
        New-Item -ItemType Directory -Path (Join-Path $root 'tools') -Force | Out-Null
        Copy-Item -LiteralPath $script -Destination (Join-Path $root 'tools\make-update-manifest.ps1')
        [System.IO.File]::WriteAllText((Join-Path $root 'CHANGELOG.md'), (@('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- From the default file.', '', '[0.1.1]: https://example.invalid/tag') -join "`n"), (New-Object System.Text.UTF8Encoding($false)))
        $out = Join-Path $dir 'default.json'
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$(Join-Path $root 'tools\make-update-manifest.ps1')`"", '-Version', '0.1.1', '-SigFile', "`"$sig`"", '-OutFile', "`"$out`"", '-PubDate', '2026-11-02T10:00:00Z') -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'default.out') -RedirectStandardError (Join-Path $dir 'default.err')
        Assert-Equal $p.ExitCode 0 "exit: $(Get-Content -LiteralPath (Join-Path $dir 'default.err') -Raw)"
        $m = Get-Content -LiteralPath $out -Encoding UTF8 -Raw | ConvertFrom-Json
        Assert-Equal $m.notes '- From the default file.' 'the notes come from the CHANGELOG.md next to tools'
    }
    Test-Case 'release workflow: the release body is the notes file, with the generated list after it' {
        $info = Get-WorkflowJobs $workflowPath
        $sign = $info.Jobs['sign']
        $publish = $info.Jobs['publish']
        # The sign job writes the notes from the same extractor with the whole argument -NotesFile dist/release-notes.md
        # (a longer path, such as .md.tmp, is another file), and the signature artifact carries that file.
        $latest = Get-WorkflowStep -Job $sign -Marker 'name: Write latest.json'
        $latestRun = Get-StepRun $latest
        Assert-Equal ([regex]::Matches($latestRun, '-NotesFile\b').Count) 1 'one -NotesFile in the Write latest.json step'
        Assert-True ($latestRun -match '(?m)(^|\s)-NotesFile dist/release-notes\.md(\s|$)') "the step passes -NotesFile dist/release-notes.md as a whole argument: [$latestRun]"
        $uploads = @(Get-WorkflowSteps $sign | Where-Object { $_ -match 'uses:\s*actions/upload-artifact' -and (Get-StepWith $_)['name'] -eq 'signature' })
        Assert-Equal $uploads.Count 1 'exactly one upload-artifact step named signature in the sign job'
        $paths = @((Get-StepBlock -Step $uploads[0] -Key 'path') -split "`n" | ForEach-Object { $_.Trim() })
        Assert-True ($paths -ccontains 'dist/release-notes.md') "the signature artifact's path list holds dist/release-notes.md: [$($paths -join ' | ')]"
        # The publish job downloads both artifacts into dist, where the check and the release step read them.
        $downloads = @(Get-WorkflowSteps $publish | Where-Object { $_ -match 'uses:\s*actions/download-artifact' })
        Assert-Equal $downloads.Count 2 'two download-artifact steps in the publish job'
        Assert-Equal (($downloads | ForEach-Object { (Get-StepWith $_)['name'] } | Sort-Object) -join ',') 'installer,signature' 'the downloads are installer and signature'
        foreach ($d in $downloads) { Assert-Equal (Get-StepWith $d)['path'] 'dist' "the download of [$((Get-StepWith $d)['name'])] goes to path: dist" }
        # The release step itself carries the body, not another step of the job.
        Assert-Equal ([regex]::Matches($publish, 'uses:\s*softprops/action-gh-release').Count) 1 'exactly one softprops/action-gh-release step in the publish job'
        $release = Get-WorkflowStep -Job $publish -Marker 'softprops/action-gh-release'
        $with = Get-StepWith $release
        Assert-Equal $with['body_path'] 'dist/release-notes.md' 'body_path is a key of the release step with: block'
        Assert-Equal $with['generate_release_notes'] 'true' 'generate_release_notes is a key of the release step with: block'
        # The check runs before the release step.
        Assert-True ($publish.IndexOf('name: The release notes are there') -lt $publish.IndexOf('softprops/action-gh-release')) 'the check runs before the release'
    }
    Test-Case 'release workflow: the release stops when the notes file is missing or empty' {
        $info = Get-WorkflowJobs $workflowPath
        $publish = $info.Jobs['publish']
        $step = Get-WorkflowStep -Job $publish -Marker 'name: The release notes are there'
        # The step's own run: block, run with bash the way the runner runs it.
        $run = Get-StepRun $step
        Assert-True ($run.Trim() -ne '') 'the step has a run: block'
        $work = Join-Path $dir 'bash-step'
        New-Item -ItemType Directory -Path (Join-Path $work 'dist') -Force | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $work 'step.sh'), ($run -replace "`r`n", "`n") + "`n", (New-Object System.Text.UTF8Encoding($false)))
        $notes = Join-Path $work 'dist\release-notes.md'
        Remove-Item -LiteralPath $notes -ErrorAction SilentlyContinue
        $missing = Invoke-RunnerBash -WorkDir $work -ScriptName 'step.sh'
        [System.IO.File]::WriteAllText($notes, '')
        $empty = Invoke-RunnerBash -WorkDir $work -ScriptName 'step.sh'
        # A notes line that starts with :: must never reach the log: the runner reads workflow commands from any line.
        $noteText = "::error::injected`n::set-output name=x::y`n### Added`n"
        [System.IO.File]::WriteAllText($notes, $noteText)
        $real = Invoke-RunnerBash -WorkDir $work -ScriptName 'step.sh'
        Assert-True ($missing.Exit -ne 0) 'a missing notes file stops the release'
        Assert-True ($empty.Exit -ne 0) 'an empty notes file stops the release'
        Assert-Equal $real.Exit 0 "a real notes file lets the release through: $($real.Err)"
        $bytes = (New-Object System.Text.UTF8Encoding($false)).GetByteCount($noteText)
        # Both streams carry only the count line: stdout is that line and stderr is empty, so no notes text reaches the log.
        Assert-Equal "$($real.Out)".Trim() "dist/release-notes.md: 3 lines, $bytes bytes" 'stdout is only the count line'
        Assert-Equal "$($real.Err)".Trim() '' 'stderr is empty'
    }
    Test-Case 'release workflow: every job and step uses only the keys the workflow uses today' {
        $raw = Get-Content -LiteralPath $workflowPath -Raw
        $info = Get-WorkflowJobsFromText $raw
        Assert-Equal (($info.Jobs.Keys | Sort-Object) -join ',') 'build,dispatch-site,publish,sign' 'the jobs are build, sign, publish and the site dispatch'
        foreach ($n in 'build', 'sign', 'publish', 'dispatch-site') { Assert-True ((Get-WorkflowSteps $info.Jobs[$n]).Count -ge 1) "job [$n] holds its steps" }
        # One rule: a key is the text before the first colon at a job or step key indent, quotes off; only the written-out sets pass.
        $violations = @(Get-WorkflowViolations $raw)
        Assert-Equal $violations.Count 0 "keys outside the allowlist, each with its job, step and line:`n$($violations -join "`n")"
    }
    Test-Case 'release workflow: the allowlist catches each of the guard forms listed here (job-level and step-level keys, quoted and escaped keys, a flow map, a new top-level key)' {
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $checkName = '      - name: The release notes are there'
        $variants = [ordered]@{
            'job-level if on sign'           = { param($t) $t.Replace("    needs: build`n", "    needs: build`n    if: `${{ false }}`n") }
            'job-level if on build'          = { param($t) $t.Replace("  build:`n    runs-on: windows-latest`n", "  build:`n    runs-on: windows-latest`n    if: `${{ false }}`n") }
            'escaped "\x69f" on the check'   = { param($t) $t.Replace($checkName, "$checkName`n        `"\x69f`": `${{ false }}") }
            'quoted "if" on the check'       = { param($t) $t.Replace($checkName, "$checkName`n        `"if`": `${{ false }}") }
            'if with a space before colon'   = { param($t) $t.Replace($checkName, "$checkName`n        if : `${{ false }}") }
            '- if above the check name'      = { param($t) $t.Replace($checkName, "      - if: `${{ false }}`n        name: The release notes are there") }
            'continue-on-error on the check' = { param($t) $t.Replace($checkName, "$checkName`n        continue-on-error: true") }
            'flow-map step with if'          = { param($t) $t.Replace($checkName, "      - {name: Extra, if: false, run: echo hi}`n$checkName") }
            'working-directory on the check' = { param($t) $t.Replace($checkName, "$checkName`n        working-directory: app") }
            'actions on the build job'        = { param($t) $t.Replace("  build:`n    runs-on: windows-latest`n    permissions:`n      contents: read`n", "  build:`n    runs-on: windows-latest`n    permissions:`n      contents: read`n      actions: write`n") }
            'a new top-level key'            = { param($t) "if: false`n$t" }
        }
        foreach ($k in $variants.Keys) {
            $mutated = & $variants[$k] $base
            Assert-True ($mutated -ne $base) "variant [$k] changed the workflow text"
            Assert-True (@(Get-WorkflowViolations $mutated).Count -gt 0) "variant [$k] is a violation"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the shape guard checks the permission values, not only the keys' {
        # The shape guard used to read the keys of a permissions block and nothing else. A block
        # that holds no key at all (write-all, read-all) held no key to read, so it passed, and so
        # did a key with a value nobody wanted (admin). The sign job holds the update signing key:
        # it may never hold a write.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $cases = [ordered]@{
            'write-all on the sign job'             = { param($t) Set-SignPermissions -Text $t -Block "    permissions: write-all`n" }
            'read-all on the build job'             = { param($t) $t.Replace("  build:`n    runs-on: windows-latest`n    permissions:`n      contents: read`n", "  build:`n    runs-on: windows-latest`n    permissions: read-all`n") }
            'contents: admin on the publish job'    = { param($t) $t.Replace("      contents: write # the only job that can write to the release", "      contents: admin") }
            'contents: write on the sign job'       = { param($t) Set-SignPermissions -Text $t -Block "    permissions:`n      contents: write`n" }
            'a flow map with write on the sign job' = { param($t) Set-SignPermissions -Text $t -Block "    permissions: { contents: write }`n" }
            'a flow map with admin on the build job' = { param($t) $t.Replace("  build:`n    runs-on: windows-latest`n    permissions:`n      contents: read`n", "  build:`n    runs-on: windows-latest`n    permissions: { contents: admin }`n") }
            'a quoted permissions key on the sign job' = { param($t) Set-SignPermissions -Text $t -Block "    `"permissions`":`n      contents: write`n" }
            'a space before the colon on the sign job' = { param($t) Set-SignPermissions -Text $t -Block "    permissions :`n      contents: write`n" }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation of the shape guard"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the signing key is behind the release environment, and the site dispatch is a job of its own' {
        # #234: the key is an environment secret of `release`, and only the sign job names the
        # environment, so no other job can read the key whatever the file says. #189: `actions: write` is
        # the dispatch job's alone, and that job runs no third-party action. #432: the dispatch runs at
        # `main`, the one ref the `github-pages` environment allows, so the site updates after a release.
        $raw = (Get-Content -LiteralPath $workflowPath -Raw) -replace "`r`n", "`n"
        $signEnv = @(Get-SignEnvironmentViolations $raw)
        Assert-Equal $signEnv.Count 0 "the real release.yml's sign job names the release environment:`n$($signEnv -join "`n")"
        $dispatch = @(Get-DispatchViolations $raw)
        Assert-Equal $dispatch.Count 0 "the real release.yml starts the site from its own job:`n$($dispatch -join "`n")"
        # The guard reads a line that is there, so a green result is not an empty read.
        Assert-True ($raw.Contains("    environment: release`n")) 'the sign job names the environment'
        Assert-True ($raw.Contains('gh workflow run pages.yml --ref main')) 'the dispatch names main'
        $base = (Get-WorkflowJobsFromText $raw).Text
        $envLine = "    environment: release`n"
        $cases = [ordered]@{
            'no environment on the sign job'         = { param($t) $t.Replace($envLine, '') }
            'another environment on the sign job'    = { param($t) $t.Replace($envLine, "    environment: test-build`n") }
            'the environment on the build job'       = { param($t) $t.Replace($envLine, '').Replace("  build:`n    runs-on: windows-latest`n", "  build:`n    runs-on: windows-latest`n    environment: release`n") }
            'actions: write back on the publish job' = { param($t) $t.Replace("      contents: write # the only job that can write to the release`n", "      contents: write # the only job that can write to the release`n      actions: write`n") }
            'no job of its own for the dispatch'     = { param($t) $t.Replace("  dispatch-site:`n", "  site-dispatch:`n") }
            'the dispatch at the tag again'          = { param($t) $t.Replace('gh workflow run pages.yml --ref main', 'gh workflow run pages.yml --ref "$GITHUB_REF_NAME"') }
            'a ref that is not main'                 = { param($t) $t.Replace('gh workflow run pages.yml --ref main', 'gh workflow run pages.yml --ref develop') }
            'an action in the dispatch job'          = { param($t) $t.Replace("      - name: Build the site`n", "      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4`n`n      - name: Build the site`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-SignEnvironmentViolations $mutated) + @(Get-DispatchViolations $mutated) + @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the shape guard checks the top-level permissions block' {
        # The rule: a top-level permissions block applies to every job, so it is checked like a
        # job's own block and may hold only what every job may hold: the key contents, and the
        # values read and none. The case from the issue: the block moved to the top level with
        # actions: write, and the sign job's own block gone.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $cases = [ordered]@{
            'the issue case: { actions: write } at the top level, the sign job left with none' = { param($t) Set-SignPermissions -Text (Set-TopPermissions -Text $t -Block "permissions: { actions: write }`n") -Block '' }
            'write-all at the top level'             = { param($t) Set-TopPermissions -Text $t -Block "permissions: write-all`n" }
            '{ contents: write } at the top level'    = { param($t) Set-TopPermissions -Text $t -Block "permissions: { contents: write }`n" }
            '{ actions: read } at the top level'      = { param($t) Set-TopPermissions -Text $t -Block "permissions: { actions: read }`n" }
            'a block at the top level with contents: write' = { param($t) Set-TopPermissions -Text $t -Block "permissions:`n  contents: write`n" }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation of the shape guard"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the real release.yml passes the permission rules and the guard reads its blocks' {
        $raw = (Get-Content -LiteralPath $workflowPath -Raw) -replace "`r`n", "`n"
        Assert-Equal @(Get-WorkflowViolations $raw).Count 0 'the real release.yml has no violation'
        # The guard is not passing because it reads nothing: each of the file's own blocks, with
        # one value changed, is a violation.
        $mutated = $raw.Replace("      contents: write # the only job that can write to the release", "      contents: admin")
        Assert-True ($mutated -ne $raw) 'the publish job block changed'
        Assert-True (@(Get-WorkflowViolations $mutated).Count -gt 0) 'the guard reads the publish job block'
        $mutated = $raw.Replace("permissions:`n  contents: read`n", "permissions:`n  contents: admin`n")
        Assert-True ($mutated -ne $raw) 'the top-level block changed'
        Assert-True (@(Get-WorkflowViolations $mutated).Count -gt 0) 'the guard reads the top-level block'
        $mutated = $raw.Replace("    timeout-minutes: 10`n    environment: release`n    permissions:`n      contents: read`n", "    timeout-minutes: 10`n    environment: release`n    permissions:`n      contents: admin`n")
        Assert-True ($mutated -ne $raw) 'the sign job block changed'
        Assert-True (@(Get-WorkflowViolations $mutated).Count -gt 0) 'the guard reads the sign job block'
    }
    Test-Case 'release workflow: the shape guard needs a permissions block for every job' {
        # The rule: a job may hold its own permissions block, or inherit the top-level one, but it
        # may hold neither. With no block anywhere, the job gets the repository's default token
        # permissions, which the file does not show, so the guard cannot see what the job holds.
        # The sign job holds the update signing key, so its missing block is the dangerous case.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        # The sign job's own block, gone.
        $noSignBlock = Set-SignPermissions -Text $base -Block ''
        # The top-level block, gone.
        $noTopBlock = Set-TopPermissions -Text $base -Block ''
        # Neither: the sign job has nothing of its own and nothing to inherit.
        $neither = Set-SignPermissions -Text $noTopBlock -Block ''
        Assert-True ($neither -ne $base) 'the workflow text changed'
        $v = @(Get-WorkflowViolations $neither)
        Assert-True ($v.Count -gt 0) 'the sign job with no permissions block at all is a violation'
        $named = @($v | Where-Object { $_ -match '\[sign\]' })
        Assert-True ($named.Count -gt 0) "the violation names the sign job:`n$($v -join "`n")"
        # The sign job's own block gone, the top-level block there: the job inherits it, so it passes.
        Assert-Equal @(Get-WorkflowViolations $noSignBlock).Count 0 "the sign job inherits the top-level block:`n$(@(Get-WorkflowViolations $noSignBlock) -join "`n")"
        # The top-level block gone, every job holding its own: every job is explicit, so it passes.
        Assert-Equal @(Get-WorkflowViolations $noTopBlock).Count 0 "every job holds its own block:`n$(@(Get-WorkflowViolations $noTopBlock) -join "`n")"
        # The real file passes.
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the real release.yml has none'
    }
    Test-Case 'release workflow: the permission guard reports the block of a job that is not on the allowlist' {
        # The permission guard used to skip a job it did not know, so a job outside the allowlist
        # could hold any permissions at all and the guard said nothing about it. The job allowlist
        # in the workflow guard catches the job itself; this makes the permission function correct
        # on its own, so it is called directly here.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $mutated = $base.Replace("  publish:`n", "  deploy:`n    runs-on: ubuntu-latest`n    permissions:`n      contents: write`n`n  publish:`n")
        Assert-True ($mutated -ne $base) 'the workflow text changed'
        $v = @(Get-PermissionViolations $mutated)
        Assert-True ($v.Count -gt 0) 'the permissions block of a job outside the allowlist is a violation'
        $named = @($v | Where-Object { $_ -match '\[deploy\]' })
        Assert-True ($named.Count -gt 0) "the violation names the job:`n$($v -join "`n")"
        # The workflow guard sees it too.
        Assert-True (@(Get-WorkflowViolations $mutated).Count -gt 0) 'the workflow guard sees it too'
        # The real file holds no such job.
        Assert-Equal @(Get-PermissionViolations $base).Count 0 'the real release.yml has none'
    }
    Test-Case 'release workflow: the shape guard reports a job that is defined twice' {
        # The splitter kept the last copy of a job, so a second job with the same name was
        # invisible: the guard read one copy and said nothing about the other. A duplicate job is a
        # violation, the way a second permissions key in one job is.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        # Two sign jobs: the first holds a write, the second the read the file has today. The
        # splitter keeps the last copy, so only the duplicate tells the two apart.
        $mutated = $base.Replace("  sign:`n", "  sign:`n    runs-on: ubuntu-latest`n    permissions:`n      contents: write`n`n  sign:`n")
        Assert-True ($mutated -ne $base) 'the workflow text changed'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-True ($v.Count -gt 0) 'a job defined twice is a violation'
        $named = @($v | Where-Object { $_ -match '\[sign\]' })
        Assert-True ($named.Count -gt 0) "the violation names the job:`n$($v -join "`n")"
        $twice = @($v | Where-Object { $_ -match 'twice' })
        Assert-True ($twice.Count -gt 0) "the violation says the job is defined twice:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: only the sign step may name a secret' {
        # The key is the one secret the release signs with. The raw file is scanned, every line
        # (comments and shell text included): a secret named anywhere outside the sign step, under
        # any key or none, is a failure. toJSON(secrets) hands over every secret there is, and a
        # "#" line inside a run: | block is shell text, not a YAML comment.
        $raw = Get-Content -LiteralPath $workflowPath -Raw
        $violations = @(Get-SecretViolations $raw)
        Assert-Equal $violations.Count 0 "a secret outside the sign job:`n$($violations -join "`n")"
        $info = Get-WorkflowJobs $workflowPath
        Assert-True ($info.Jobs['sign'] -match '(?i)secrets\.') 'the sign job still reads its secret'
    }
    Test-Case 'release workflow: the secrets check catches the secrets context written plainly on a line outside the sign step' {
        # Each mutant is built from the raw text (LF line ends), the text the guard reads, and must
        # differ from it. The guard scans lines: it catches the word secrets written plainly outside
        # the sign step's lines. It does not decode YAML (escapes, aliases, folded lines), so the
        # boundary that holds whatever the file says is an environment-scoped secret (issue #90).
        $base = (Get-Content -LiteralPath $workflowPath -Raw) -replace "`r`n", "`n"
        $all = '${{ toJSON(secrets) }}'
        $key = '${{ secrets.UPDATE_SIGNING_KEY }}'
        $checkout = "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`n        with:`n          persist-credentials: false`n"
        $variants = [ordered]@{
            'toJSON(secrets) in a publish step env'       = { param($t) $t.Replace("      - name: Build the site`n        env:`n", "      - name: Build the site`n        env:`n          ALL_SECRETS: $all`n") }
            'secrets.UPDATE_SIGNING_KEY in a publish with' = { param($t) $t.Replace("        with:`n          files: |`n", "        with:`n          key: $key`n          files: |`n") }
            'secrets.GITHUB_TOKEN in a build step'        = { param($t) $t.Replace($checkout, $checkout + "          token: `${{ secrets.GITHUB_TOKEN }}`n") }
            'a # line inside publish run: |'              = { param($t) $t.Replace("          # Only the size is printed:", "          # $key`n          # Only the size is printed:") }
            'top-level env with the key'                  = { param($t) $t.Replace("`njobs:`n", "`nenv:`n  K: $key`n`njobs:`n") }
            'top-level toJSON(secrets)'                   = { param($t) $t.Replace("`njobs:`n", "`nenv:`n  ALL: $all`n`njobs:`n") }
            'publish: # x with toJSON(secrets) in env'    = { param($t) $t.Replace("`n  publish:`n", "`n  publish: # x`n    env:`n      ALL: $all`n") }
            'quoted publish key with toJSON(secrets)'     = { param($t) $t.Replace("`n  publish:`n", "`n  'publish':`n    env:`n      ALL: $all`n") }
            'secrets[ in a publish run'                   = { param($t) $t.Replace("        run: cd dist && sha256sum -c *.sha256`n", "        run: cd dist && echo `${{ secrets['UPDATE_SIGNING_KEY'] }}`n") }
            'upper-case SECRETS in a build step'          = { param($t) $t.Replace($checkout, $checkout + "          token: `${{ SECRETS.GITHUB_TOKEN }}`n") }
            'a comment in the build job'                  = { param($t) $t.Replace("  build:`n    runs-on: windows-latest`n", "  build:`n    # `${{ secrets.UPDATE_SIGNING_KEY }}`n    runs-on: windows-latest`n") }
            'a comment inside the publish job'            = { param($t) $t.Replace("`n  publish:`n", "`n  publish:`n  # reads secrets`n") }
            'a comment after sign, then a secret in publish' = { param($t) $t.Replace("`n  publish:`n", "`n# a note`n  publish:`n    env:`n      ALL: $all`n") }
            'a comment at the top of the file'            = { param($t) "# secrets`n$t" }
            'the sign job renamed, so not found'          = { param($t) $t.Replace("`n  sign:`n", "`n  signer:`n") }
            'a second sign key'                           = { param($t) $t.Replace("`n  publish:`n", "`n  sign:`n    runs-on: ubuntu-latest`n`n  publish:`n") }
            'top-level env with a sign: key, the key moved there and the sign job renamed' = { param($t) $t.Replace("          TAURI_SIGNING_PRIVATE_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n", '').Replace("`n  sign:`n", "`n  signer:`n").Replace("`njobs:`n", "`nenv:`n  sign:`n    UPDATE_SIGNING_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n`njobs:`n") }
        }
        foreach ($k in $variants.Keys) {
            $mutated = & $variants[$k] $base
            Assert-True ($mutated -ne $base) "variant [$k] changed the workflow text"
            Assert-True (@(Get-SecretViolations $mutated).Count -gt 0) "variant [$k] is a violation"
        }
        Assert-Equal @(Get-SecretViolations $base).Count 0 'the unmutated workflow has none'
        # These must PASS: a comment at column 0 or two spaces inside the sign job does not end its
        # range (the secret line after it is still the sign job's), and plain text that only looks
        # like YAML syntax (a glob, an emphasised step name) is not a violation.
        $signEnv = "        env:`n          TAURI_SIGNING_PRIVATE_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n"
        $clean = [ordered]@{
            'a column-0 comment inside the sign job'        = { param($t) $t.Replace($signEnv, "# a note`n" + $signEnv) }
            'a two-space comment inside the sign job'       = { param($t) $t.Replace($signEnv, "  # a note`n" + $signEnv) }
            'both comments, then the secret line'           = { param($t) $t.Replace($signEnv, "# a note`n  # another`n`n" + $signEnv) }
            'ls *-setup.exe in a publish run'               = { param($t) $t.Replace("        run: cd dist && sha256sum -c *.sha256`n", "        run: cd dist && ls *-setup.exe`n") }
            '*release* in a publish step name'              = { param($t) $t.Replace('      - name: The release notes are there', '      - name: The *release* notes are there') }
        }
        foreach ($k in $clean.Keys) {
            $mutated = & $clean[$k] $base
            Assert-True ($mutated -ne $base) "clean variant [$k] changed the workflow text"
            Assert-Equal @(Get-SecretViolations $mutated).Count 0 "clean variant [$k] has no violation"
        }
    }
    # ---- #52: guards against future edits to release.yml ----

    Test-Case 'release workflow: the sign step signs the version of the tag, never a hard-coded one' {
        # The signature and the manifest must carry the version of the tag. A hard-coded version
        # signs an old installer with a new version number, and the updater would offer it.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $cases = [ordered]@{
            'a hard-coded -Version'              = { param($t) $t.Replace('-Version $v', '-Version 0.1.0') }
            'a hard-coded --app-version'         = { param($t) $t.Replace('--app-version $v', '--app-version 0.1.0') }
            'a version that is not the tag''s'   = { param($t) $t.Replace("`$v = `$env:GITHUB_REF_NAME.TrimStart('v')", "`$v = '0.1.0'") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the publish job runs the release right after the notes check' {
        # A step between the check and the release could rewrite dist/release-notes.md after the
        # check read it, so the release body would be text nobody checked.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $notes = '      - name: The release notes are there'
        $mutated = $base.Replace($notes, "$notes`n      - name: Rewrite the notes`n        shell: bash`n        run: printf tampered > dist/release-notes.md")
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-True ($v.Count -gt 0) "a step between the notes check and the release is a violation:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the release step takes only the inputs it takes today' {
        # The release step's with: block is the whole contract with the release: the files, the body
        # and the generated list of merged pull requests. An input nobody checked (draft: true makes
        # a draft release the updater never sees) passes the suite today.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $body = "          body_path: dist/release-notes.md`n"
        $cases = [ordered]@{
            'draft: true'                   = { param($t) $t.Replace($body, "$body          draft: true`n") }
            'prerelease: true'              = { param($t) $t.Replace($body, "$body          prerelease: true`n") }
            'another body_path'             = { param($t) $t.Replace($body, "          body_path: dist/other.md`n") }
            'generate_release_notes: false' = { param($t) $t.Replace("          generate_release_notes: true`n", "          generate_release_notes: false`n") }
            'no body_path at all'           = { param($t) $t.Replace($body, '') }
            'a file that is not attached'   = { param($t) $t.Replace("            dist/latest.json`n", "            dist/latest.json`n            dist/other.txt`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the build job may not hold a write' {
        # The permission values are pinned (#160). This names the case from #52: the build job runs
        # the project's own build code, so a write there is a write with the release key in reach.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $mutated = $base.Replace("  build:`n    runs-on: windows-latest`n    permissions:`n      contents: read`n", "  build:`n    runs-on: windows-latest`n    permissions:`n      contents: write`n")
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-True ($v.Count -gt 0) "a write in the build job is a violation:`n$($v -join "`n")"
        $named = @($v | Where-Object { $_ -match '\[build\]' })
        Assert-True ($named.Count -gt 0) "the violation names the build job:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the secrets context is caught outside the sign step' {
        # The one step that signs may name the one secret it signs with. Anywhere else, and with no
        # dot (toJSON(secrets) hands over every secret there is, secrets['X'] reads one), the guard
        # must see it: the other steps of the sign job are its neighbours.
        $base = (Get-Content -LiteralPath $workflowPath -Raw) -replace "`r`n", "`n"
        $all = '${{ toJSON(secrets) }}'
        $cases = [ordered]@{
            'toJSON(secrets) in the sign job, outside the sign step' = { param($t) $t.Replace("      - name: Write latest.json`n        shell: pwsh`n", "      - name: Write latest.json`n        shell: pwsh`n        env:`n          ALL: $all`n") }
            'secrets[ in the sign job, outside the sign step'         = { param($t) $t.Replace("        run: |`n          `$v = `$env:GITHUB_REF_NAME.TrimStart('v')`n", "        run: |`n          echo `${{ secrets['UPDATE_SIGNING_KEY'] }}`n          `$v = `$env:GITHUB_REF_NAME.TrimStart('v')`n") }
            'toJSON(secrets) inside the sign step'                    = { param($t) $t.Replace("          TAURI_SIGNING_PRIVATE_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n", "          TAURI_SIGNING_PRIVATE_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n          ALL_SECRETS: $all`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-SecretViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation of the secrets guard:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-SecretViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: a step key at an indent the guard cannot read is flagged, not skipped' {
        # The allowlist reads a step's keys at the indent the dash line sets. A step written as
        # "-   name:" puts its keys at column 10: the guard must read them there, or say the indent
        # is not one it reads. Skipping them would hide an "if:" that skips the build.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $step = "      - run: npm ci`n        working-directory: app/web"
        $moved = "      -   run: npm ci`n          working-directory: app/web"
        Assert-True ($base.Contains($step)) 'the npm ci step is in the workflow'
        # The re-indented step, read at its own indent: nothing to report.
        $mutated = $base.Replace($step, $moved)
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        Assert-Equal @(Get-WorkflowViolations $mutated).Count 0 "the re-indented step is read, not skipped:`n$(@(Get-WorkflowViolations $mutated) -join "`n")"
        # A key the allowlist forbids, hidden at that indent.
        $mutated = $base.Replace($step, "$moved`n          if: `${{ false }}")
        Assert-True ($mutated -ne $base) 'the second mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-True ($v.Count -gt 0) "a key at column 10 is read:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: a working-directory is allowed only on the step that needs it' {
        # Only the npm ci step runs in another folder. A working-directory on any other step could
        # point a build at the wrong tree, and the allowlist used to allow it on every build step.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $cases = [ordered]@{
            'on the installer tests step' = { param($t) $t.Replace("      - name: Installer tests`n        shell: pwsh`n", "      - name: Installer tests`n        shell: pwsh`n        working-directory: app/web`n") }
            'on the build the installer step' = { param($t) $t.Replace("      - name: Build the installer`n        shell: pwsh`n", "      - name: Build the installer`n        shell: pwsh`n        working-directory: app/web`n") }
            'on a publish step'           = { param($t) $t.Replace("      - name: The release notes are there`n        shell: bash`n", "      - name: The release notes are there`n        shell: bash`n        working-directory: dist`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        # The npm ci step keeps its own working-directory.
        Assert-True ($base.Contains("      - run: npm ci`n        working-directory: app/web")) 'the npm ci step runs in app/web'
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the sign step signs the version of the tag, whatever spelling the flag has' {
        # The version the sign step signs must be the version of the tag. The flag may be written
        # with a space, with an equals sign or with a quote attached to it: a hard-coded version in
        # any of those spellings is a violation, and the version of the tag is not.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $signHead = "          if (-not `$env:TAURI_SIGNING_PRIVATE_KEY) { throw 'the UPDATE_SIGNING_KEY secret is not set' }`n          `$v = `$env:GITHUB_REF_NAME.TrimStart('v')`n"
        $cases = [ordered]@{
            'a hard-coded --app-version=0.1.0'  = { param($t) $t.Replace('--app-version $v', '--app-version=0.1.0') }
            'a hard-coded -Version=0.1.0'        = { param($t) $t.Replace('-Version $v', '-Version=0.1.0') }
            'a hard-coded --app-version"0.1.0"' = { param($t) $t.Replace('--app-version $v', '--app-version"0.1.0"') }
            'a hard-coded -Version"0.1.0"'       = { param($t) $t.Replace('-Version $v', '-Version"0.1.0"') }
            'a quoted --app-version with no $v from the tag' = { param($t) $t.Replace('--app-version $v', '--app-version"$v"').Replace($signHead, "          if (-not `$env:TAURI_SIGNING_PRIVATE_KEY) { throw 'the UPDATE_SIGNING_KEY secret is not set' }`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-WorkflowViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        # The version of the tag, in every spelling, is not a violation.
        $clean = [ordered]@{
            'the version of the tag, quoted'            = { param($t) $t.Replace('-Version $v', '-Version "$v"') }
            'the version of the tag, quoted with ='     = { param($t) $t.Replace('-Version $v', '-Version="$v"') }
            'the version of the tag, quoted for the signer' = { param($t) $t.Replace('--app-version $v', '--app-version "$v"') }
        }
        foreach ($k in $clean.Keys) {
            $mutated = & $clean[$k] $base
            Assert-True ($mutated -ne $base) "clean variant [$k] changed the workflow text"
            Assert-Equal @(Get-WorkflowViolations $mutated).Count 0 "clean variant [$k] has no violation:`n$(@(Get-WorkflowViolations $mutated) -join "`n")"
        }
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the version pin reads a step that runs one line as well as a step that runs a block' {
        # The version the sign job signs was read from the run: | block only, so a step that passed
        # the version on one line was not read at all.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $runBlock = "        run: |`n          `$v = `$env:GITHUB_REF_NAME.TrimStart('v')`n          pwsh -NoProfile -File tools/make-update-manifest.ps1 -Version `$v -SigFile `"dist/canvas-rgb-setup-`$v.exe.sig`" -OutFile dist/latest.json -NotesFile dist/release-notes.md`n          if (`$LASTEXITCODE -ne 0) { throw 'make-update-manifest.ps1 failed' }`n          Get-Content dist/latest.json"
        $runOne = "        run: `$v = `$env:GITHUB_REF_NAME.TrimStart('v'); pwsh -NoProfile -File tools/make-update-manifest.ps1 -Version 0.1.0 -SigFile `"dist/canvas-rgb-setup-0.1.0.exe.sig`" -OutFile dist/latest.json -NotesFile dist/release-notes.md; if (`$LASTEXITCODE -ne 0) { throw 'make-update-manifest.ps1 failed' }; Get-Content dist/latest.json"
        Assert-True ($base.Contains($runBlock)) 'the manifest step runs a block'
        $mutated = $base.Replace($runBlock, $runOne)
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-True ($v.Count -gt 0) "a one-line run with a hard-coded version is a violation:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: a map in with: may hold a map of its own, and the key after it is read' {
        # The guard read the keys of a with: map with one indent, so a key after a nested map looked
        # like an indent the guard cannot read, and the whole step was reported.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $checkout = "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`n        with:`n          persist-credentials: false`n`n      - name: Tag matches the workspace version"
        $nested = "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`n        with:`n          persist-credentials: false`n          nested:`n            deep: value`n          fetch-depth: 1`n`n      - name: Tag matches the workspace version"
        Assert-True ($base.Contains($checkout)) 'the build job checks out with persist-credentials: false'
        $mutated = $base.Replace($checkout, $nested)
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-Equal $v.Count 0 "the nested map and the key after it are read:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the working-directory is allowed only on a step that runs npm ci and nothing else' {
        # The rule was checked against the first line of the step's run, so a second line rode along
        # with the npm ci the rule named.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $step = "      - run: npm ci`n        working-directory: app/web"
        $more = "      - run: |`n          npm ci`n          evil-command`n        working-directory: app/web"
        Assert-True ($base.Contains($step)) 'the npm ci step is in the workflow'
        $mutated = $base.Replace($step, $more)
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-True ($v.Count -gt 0) "a step that runs more than npm ci is a violation:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: a quoted value in the release step is the value it names' {
        # The release step's inputs and its files may be written in quotes: the value is the same.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $mutated = $base.Replace("          body_path: dist/release-notes.md`n", "          body_path: `"dist/release-notes.md`"`n")
        $mutated = $mutated.Replace("          generate_release_notes: true`n", "          generate_release_notes: `"true`"`n")
        $mutated = $mutated.Replace("            dist/canvas-rgb-setup-*.exe`n", "            `"dist/canvas-rgb-setup-*.exe`"`n")
        $mutated = $mutated.Replace("            dist/canvas-rgb-setup-*.exe.sha256`n", "            `"dist/canvas-rgb-setup-*.exe.sha256`"`n")
        $mutated = $mutated.Replace("            dist/canvas-rgb-setup-*.exe.sig`n", "            `"dist/canvas-rgb-setup-*.exe.sig`"`n")
        $mutated = $mutated.Replace("            dist/latest.json`n", "            `"dist/latest.json`"`n")
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkflowViolations $mutated)
        Assert-Equal $v.Count 0 "the quoted values are the values the release step takes:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'release workflow: the sign step is found whatever the indent of its dash line' {
        # The secrets guard found the sign step by its exact spelling, so a clean re-indent of the
        # step ("-   name:") was reported as a step that was not there.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $workflowPath -Raw)).Text
        $mutated = Set-StepIndent -Text $base -Marker 'name: Sign the installer for the updater'
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        Assert-Equal @(Get-SecretViolations $mutated).Count 0 "the re-indented sign step is found:`n$(@(Get-SecretViolations $mutated) -join "`n")"
        $v = @(Get-WorkflowViolations $mutated)
        Assert-Equal $v.Count 0 "the re-indented step is read, not skipped:`n$($v -join "`n")"
        Assert-Equal @(Get-WorkflowViolations $base).Count 0 'the unmutated workflow has none'
    }
    Test-Case 'notes: the docs and the script agree on the heading with a bracketed version' {
        # The script refuses a heading whose text starts with a bracketed version ("### [0.1.0]").
        # A version later in the heading ("### Fixed [0.1.0]") is notes text, and the docs used to
        # promise the script refuses that too. The docs must name the rule the script runs, in a
        # paragraph of about a hundred words.
        $r = Invoke-Changelog -Name 'fixedver' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-03', '', '### Fixed [0.1.0]', '', '- A.', '', '## [0.1.1] - 2026-11-02', '', '- Old.', '', '[0.2.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "a heading whose version is not right after the hashes is notes text: $($r.Err)"
        Assert-True ($r.NotesText.Contains('### Fixed [0.1.0]')) 'the heading is in the notes'
        $docs = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\..\docs\releasing.md') -Raw
        $docParagraph = [regex]::Match($docs, '(?s)The script fails the release.*?Indents of 1-3 spaces are allowed\.').Value
        Assert-True ($docParagraph -ne '') 'the rule paragraph is in the docs'
        $scriptText = Get-Content -LiteralPath $script -Raw
        $descParagraph = [regex]::Match($scriptText, '(?s)The changelog is read as UTF-8.*?\(it ends the section\)\.').Value
        Assert-True ($descParagraph -ne '') 'the rule paragraph is in the script'
        foreach ($p in @(@{ Name = 'docs/releasing.md'; Text = $docParagraph }, @{ Name = 'tools/make-update-manifest.ps1'; Text = $descParagraph })) {
            # The paragraph as one line: the line breaks of the file are not part of the rule.
            $text = ($p.Text -replace "`r?`n\s*", ' ')
            Assert-True ($text -match 'that starts with a bracketed version') "$($p.Name) names the rule the script runs: $text"
            Assert-True ($text -notmatch 'any level with a bracketed version') "$($p.Name) does not promise more than the script does: $text"
            $words = @($text -split '\s+' | Where-Object { $_ -ne '' })
            Assert-True ($words.Count -le 100) "$($p.Name) keeps the rule paragraph at 100 words or fewer: $($words.Count)"
        }
    }
    Test-Case 'release workflow: the sign job''s echo of latest.json cannot carry a workflow command' {
        # The sign job prints dist/latest.json, and the notes text is inside it. The runner reads a
        # workflow command from a log line that starts with "::", and the manifest holds the whole
        # notes text on one line (JSON escapes its newlines), so no line it prints starts with "::".
        # The echo stays: the notes file itself holds such a line, and the publish job prints only
        # the size of that file.
        $r = Invoke-Changelog -Name 'cmd' -Version '0.2.0' -Lines @('# Changelog', '', '## [0.2.0] - 2026-11-03', '', '### Added', '', '- A change.', '', '::error::injected', '', '## [0.1.1] - 2026-11-02', '', '- Old.', '', '[0.2.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal @($r.NotesText -split "`r?`n" | Where-Object { $_.StartsWith('::') }).Count 1 'the notes file holds a line that starts with ::'
        $manifest = Get-Content -LiteralPath (Join-Path $dir 'cmd.json') -Raw
        $commands = @($manifest -split "`r?`n" | Where-Object { $_.TrimStart().StartsWith('::') })
        Assert-Equal $commands.Count 0 "no line of the manifest starts with :: : $($commands -join ' | ')"
    }
    Test-Case 'release workflow: the notes check step runs under bash, in the repository root' {
        $info = Get-WorkflowJobs $workflowPath
        $step = Get-WorkflowStep -Job $info.Jobs['publish'] -Marker 'name: The release notes are there'
        $keys = @(Get-WorkflowEntries ("  publish:`n    steps:`n" + $step) | Where-Object { $_.Level -eq 'step' })
        $shell = @($keys | Where-Object { $_.Key -ceq 'shell' })
        Assert-Equal $shell.Count 1 'exactly one shell: key on the check step'
        Assert-Equal $shell[0].Value 'bash' 'shell: bash (the runner runs bash --noprofile --norc -eo pipefail, as this suite does)'
        Assert-Equal @($keys | Where-Object { $_.Key -ceq 'working-directory' }).Count 0 'no working-directory on the check step'
    }
    Test-Case 'release workflow: the build job''s changelog check accepts the same version headings as the script' {
        $info = Get-WorkflowJobs $workflowPath
        $step = Get-WorkflowStep -Job $info.Jobs['build'] -Marker 'name: The changelog has this version'
        $run = Get-StepRun $step
        Assert-True ($run.Trim() -ne '') 'the step has a run: block'
        $stepFile = Join-Path $dir 'build-step.ps1'
        [System.IO.File]::WriteAllText($stepFile, $run + "`n", (New-Object System.Text.UTF8Encoding($false)))
        $cases = @(
            @{ H = '## [0.2.0] - 2026-11-02'; Ok = $true },
            @{ H = ' ## [0.2.0] - 2026-11-02'; Ok = $true },
            @{ H = '  ## [0.2.0] - 2026-11-02'; Ok = $true },
            @{ H = '   ## [0.2.0] - 2026-11-02'; Ok = $true },
            @{ H = '## [0.2.0] - 2026-11-02   '; Ok = $true },
            @{ H = '    ## [0.2.0] - 2026-11-02'; Ok = $false },
            @{ H = "`t## [0.2.0] - 2026-11-02"; Ok = $false },
            @{ H = '## [0.2.0] - 2026-11-02 (yanked)'; Ok = $false },
            @{ H = '## [0.2.0] - 2026-11-02x'; Ok = $false },
            @{ H = '## [0.2.0]  - 2026-11-02'; Ok = $false },
            @{ H = '## [0.2.0] - 2026-1-2'; Ok = $false },
            @{ H = '## [0.2.0] 2026-11-02'; Ok = $false },
            @{ H = '## [0.2.00] - 2026-11-02'; Ok = $false },
            @{ H = '## [10.2.0] - 2026-11-02'; Ok = $false }
        )
        $oldRef = $env:GITHUB_REF_NAME
        $env:GITHUB_REF_NAME = 'v0.2.0'
        try {
            foreach ($c in $cases) {
                $r = Invoke-Changelog -Name 'agree' -Version '0.2.0' -Lines @('# Changelog', '', $c.H, '', '- Notes.', '', '[0.2.0]: https://example.invalid/tag')
                $work = Join-Path $dir 'agree-build'
                New-Item -ItemType Directory -Path $work -Force | Out-Null
                Copy-Item -LiteralPath (Join-Path $dir 'agree-CHANGELOG.md') -Destination (Join-Path $work 'CHANGELOG.md') -Force
                $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$stepFile`"") -WorkingDirectory $work -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir 'agree.out') -RedirectStandardError (Join-Path $dir 'agree.err')
                $scriptOk = ($r.Exit -eq 0)
                $buildOk = ($p.ExitCode -eq 0)
                Assert-Equal $scriptOk $c.Ok "the script on [$($c.H)]: $($r.Err)"
                Assert-Equal $buildOk $scriptOk "the build job's check and the script disagree on the heading [$($c.H)]"
            }
        } finally { $env:GITHUB_REF_NAME = $oldRef }
    }
    Test-Case 'notes: a bare # or ## line inside the section is a stray heading, a bare ### is not' {
        foreach ($h in '#', '##', ' #', '  ##', '   #', '## ') {
            $r = Invoke-Changelog -Name 'bare' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- Something.', '', $h, '', 'More text.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
            Assert-True ($r.Exit -ne 0) "[$h] gives a non-zero exit"
            Assert-True ($r.Err -match 'line 9') "[$h]: the message names line 9: $($r.Err)"
            Assert-True ($r.Err -match 'not a version heading') "[$h]: the message says what is wrong: $($r.Err)"
            Assert-True ($null -eq $r.NotesText) "[$h]: no notes file"
        }
        $r = Invoke-Changelog -Name 'bare3' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '###', '', '- Something.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "a bare ### is not a level-1 or level-2 heading: $($r.Err)"
    }
    Test-Case 'notes: a heading of any level with a bracketed version inside the section is refused' {
        foreach ($h in '### [0.1.0]', '#### [0.1.0] - 2026-10-29', '###### [Unreleased]', ' ### [0.1.1-pre.1]', '### [0.1.0]: x') {
            $r = Invoke-Changelog -Name 'sub-version' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### Added', '', '- Something.', '', $h, '', 'More text.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
            Assert-True ($r.Exit -ne 0) "[$h] gives a non-zero exit"
            Assert-True ($r.Err -match 'line 9') "[$h]: the message names line 9: $($r.Err)"
            Assert-True ($r.Err -match 'not a version heading') "[$h]: the message says what is wrong: $($r.Err)"
            Assert-True ($null -eq $r.NotesText) "[$h]: no notes file"
        }
        # A bracket that is not a version stays allowed.
        $r = Invoke-Changelog -Name 'sub-bracket' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '### [Fixed]', '', '- Something.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
        Assert-Equal $r.Exit 0 "### [Fixed] is not a version: $($r.Err)"
    }
    Test-Case 'notes: a # or ## line inside a fenced code block is refused, not skipped' {
        foreach ($h in '# a shell comment', '## a heading in a fence') {
            $r = Invoke-Changelog -Name 'fenced' -Lines @('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- Something.', '', '```', $h, '```', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[0.1.0]: https://example.invalid/tag')
            Assert-Equal $r.Exit 1 "[$h] exits 1"
            Assert-True ($r.Err -match 'line 8') "[$h]: the message names line 8: $($r.Err)"
            Assert-True ($null -eq $r.NotesText) "[$h]: no notes file"
        }
    }
    Test-Case 'notes: a compare-link label that names no version fails whichever version is released' {
        $tailLines = @('', '[Unreleased]: https://example.invalid/compare', '[ref]: https://example.invalid/ref', '[0.1.0]: https://example.invalid/tag')
        foreach ($v in '0.1.1', '0.1.0') {
            $r = Invoke-Changelog -Name 'anyver' -Version $v -Lines (@('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- A.', '', '## [0.1.0] - 2026-10-29', '', '- Old.') + $tailLines)
            Assert-True ($r.Exit -ne 0) "[$v] non-zero exit"
            Assert-True ($r.Err -match 'line 12') "[$v] the message names line 12: $($r.Err)"
            Assert-True ($r.Err -match 'not a version link') "[$v] the message says what is wrong: $($r.Err)"
            Assert-True ($null -eq $r.NotesText) "[$v] no notes file"
        }
        $r = Invoke-Changelog -Name 'anyver-ok' -Version '0.1.1' -Lines (@('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- A.', '', '## [0.1.0] - 2026-10-29', '', '- Old.', '', '[Unreleased]: https://example.invalid/compare', '[0.1.1]: https://example.invalid/a', '[0.1.0]: https://example.invalid/tag'))
        Assert-Equal $r.Exit 0 "valid labels at the end: $($r.Err)"
    }

    # ---- #203: the experimental publisher ----

    # The script in its experimental mode: a dev version, the Unreleased notes and the experimental
    # address. The same script, so the same tests run against an older copy of it
    # (CANVAS_RGB_MANIFEST_SCRIPT).
    function Invoke-Experimental {
        param([string]$Version = '0.9.1-dev.42', [string]$ChangelogPath = '', [string]$Url = '', [string]$Out = '', [string]$Name = 'exp')
        $ErrorActionPreference = 'Continue'
        if (-not $ChangelogPath) { $ChangelogPath = $changelog }
        if (-not $Out) { $Out = Join-Path $dir "$Name.json" }
        Remove-Item -LiteralPath $Out -ErrorAction SilentlyContinue
        $cmd = @('-NoProfile', '-File', "`"$script`"", '-Version', $Version, '-SigFile', "`"$sig`"", '-ChangelogFile', "`"$ChangelogPath`"", '-OutFile', "`"$Out`"", '-Experimental')
        if ($Url) { $cmd += @('-Url', $Url) }
        $p = Start-Process -FilePath $ps -ArgumentList $cmd -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $dir "$Name.out") -RedirectStandardError (Join-Path $dir "$Name.err")
        $m = $null
        if (Test-Path -LiteralPath $Out) { $m = Get-Content -LiteralPath $Out -Raw | ConvertFrom-Json }
        return @{ Exit = $p.ExitCode; Err = (Get-Content -LiteralPath (Join-Path $dir "$Name.err") -Raw); Manifest = $m }
    }

    # The publisher and the test build it calls.
    # CANVAS_RGB_EXPERIMENTAL_WORKFLOW and CANVAS_RGB_TEST_BUILD_WORKFLOW point the suite at other
    # copies of the two workflows, so a broken copy can be run through the same checks without
    # touching the real files.
    $experimentalPath = if ($env:CANVAS_RGB_EXPERIMENTAL_WORKFLOW) { $env:CANVAS_RGB_EXPERIMENTAL_WORKFLOW } else { Join-Path $PSScriptRoot '..\..\.github\workflows\experimental.yml' }
    $testBuildPath = if ($env:CANVAS_RGB_TEST_BUILD_WORKFLOW) { $env:CANVAS_RGB_TEST_BUILD_WORKFLOW } else { Join-Path $PSScriptRoot '..\..\.github\workflows\test-build.yml' }

    # One scope's permissions block: the block under its own "permissions:" key, or nothing when the
    # scope has none. The keys of the block are the lines under it, so a job that holds another map
    # at the same indent (the caller's secrets: mapping) is not mistaken for a permission key.
    function Get-PermissionsBlock {
        param([string]$Text, [int]$KeyIndent, [int]$EntryIndent)
        $lines = @($Text -split "`n")
        $keys = @()
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match ('^ {' + $KeyIndent + '}["'']?permissions["'']?\s*:')) { $keys += $i }
        }
        if ($keys.Count -eq 0) { return @() }
        if ($keys.Count -gt 1) { return @(@{ Kind = 'duplicate'; Style = ''; Entries = @(); Value = ''; Used = 0; Line = $lines[$keys[1]] }) }
        return @(Get-PermissionBlock -Lines $lines -Index $keys[0] -KeyIndent $KeyIndent -EntryIndent $EntryIndent)
    }

    # ---- #203 review: the four findings ----

    # The value of a key line: the text after the colon, without a trailing comment and without
    # quotes. A "key: value # why" line holds the value.
    function Get-ScalarValue {
        param([string]$Text)
        $v = $Text.Trim()
        $c = $v.IndexOf(':')
        if ($c -ge 0) { $v = $v.Substring($c + 1).Trim() }
        $m = [regex]::Match($v, '(^|\s)#')
        if ($m.Success) { $v = $v.Substring(0, $m.Index).Trim() }
        return (Unquote-Value $v)
    }

    # The block of a trigger key (workflow_dispatch, workflow_call): the lines under it, up to the
    # next key at two spaces or fewer (the next trigger of the same on: block).
    function Get-TriggerBlock {
        param([string]$Text, [string]$Key)
        $lines = @($Text -split "`n")
        $start = -1
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match ('^ {2}' + [regex]::Escape($Key) + ':\s*$')) { $start = $i; break }
        }
        if ($start -lt 0) { return '' }
        $block = @()
        for ($i = $start + 1; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match '^\s{0,2}\S') { break }
            $block += $lines[$i]
        }
        return ($block -join "`n")
    }

    # A step's own key: the value of the key, read before the step's run: block (the block's text
    # is shell, and a line in it is not a key of the step).
    function Get-StepKeyValue {
        param([string]$Step, [string]$Key)
        foreach ($line in ($Step -split "`n")) {
            if ($line -match '^\s*(?:-\s+)?(run|files):\s*[|>]?\s*$') { return '' }
            if ($line -match ('^\s*(?:-\s+)?' + [regex]::Escape($Key) + ':\s*(.+)$')) { return (Get-ScalarValue $line) }
        }
        return ''
    }

    # Finding 1: the job that holds the write token is behind the `experimental` environment, whose
    # deployment branch policy allows main alone. GitHub refuses the deployment itself, so the
    # workflow file cannot widen it.
    function Get-EnvironmentViolations {
        param([string]$Text)
        $found = @()
        $info = Get-WorkflowJobsFromText $Text
        foreach ($name in $info.Jobs.Keys) {
            $own = @(Get-PermissionsBlock -Text $info.Jobs[$name] -KeyIndent 4 -EntryIndent 6)
            $writes = $false
            foreach ($blk in $own) {
                if ($blk.Kind -ne 'map') { continue }
                foreach ($e in $blk.Entries) {
                    if ($e.Key -ceq 'contents' -and $e.Value -ceq 'write') { $writes = $true }
                }
            }
            if (-not $writes) { continue }
            $envs = @()
            foreach ($line in ($info.Jobs[$name] -split "`n")) {
                if ($line -match '^ {4}environment:\s*(.+)$') { $envs += (Get-ScalarValue $line) }
            }
            if ($envs.Count -ne 1) {
                $found += "job [$name] holds [contents: write] and declares $($envs.Count) environments: it needs one, experimental"
            } elseif ($envs[0] -cne 'experimental') {
                $found += "job [$name] holds [contents: write] and runs in the environment [$($envs[0])], not [experimental]"
            }
        }
        return $found
    }

    # Finding 2: the job that holds the write token runs no project code: no checkout, no project
    # script, no build command. It reads the artifact the signing job made, and nothing else.
    function Get-PublishCodeViolations {
        param([string]$Text)
        $found = @()
        $info = Get-WorkflowJobsFromText $Text
        if (-not $info.Jobs.ContainsKey('publish')) { return @('the workflow has no publish job') }
        $publish = $info.Jobs['publish']
        $checkouts = @(Get-WorkflowSteps $publish | Where-Object { $_ -match 'uses:\s*actions/checkout' })
        if ($checkouts.Count -ne 0) {
            $found += "the publish job has $($checkouts.Count) checkout steps: the job that holds the write token runs no project code"
        }
        foreach ($step in @(Get-WorkflowSteps $publish)) {
            $run = Get-StepRunAll $step
            if ($run -match '(?i)tools[/\\]') {
                $found += 'the publish job names a project script: it reads the artifact it downloaded and nothing else'
            }
            if ($run -match '(?m)^\s*(npm|npx|cargo|node|yarn|pnpm|python)\b') {
                $found += "the publish job runs project code: [$($Matches[1])]"
            }
        }
        return $found
    }

    # The lines of a job's own secrets: block: the names it passes to the reusable workflow it calls.
    # A job key sits at four spaces, so a step's env: (six or deeper) is not this block; the caller's
    # block is returned whole, the expression in it included.
    function Get-JobPassedSecrets {
        param([string]$Job)
        $lines = @($Job -split "`n")
        $out = @()
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -notmatch '^ {4}secrets:\s*$') { continue }
            for ($j = $i + 1; $j -lt $lines.Count; $j++) {
                if ($lines[$j].Trim() -eq '') { continue }
                $indent = $lines[$j].Length - $lines[$j].TrimStart(' ').Length
                if ($indent -le 4) { break }
                $out += $lines[$j]
            }
            break
        }
        return ($out -join "`n")
    }

    # Finding 2b: the feed is written by the signing job, and only when the caller asked for an
    # experimental publish. A manual test build writes no feed, and its artifact is the three files
    # it has always been.
    function Get-TestBuildViolations {
        param([string]$Text)
        $found = @()
        $info = Get-WorkflowJobsFromText $Text
        # The called workflow declares the input the publisher sets.
        $call = Get-TriggerBlock -Text $Text -Key 'workflow_call'
        if ($call -notmatch '(?m)^ {6}experimental:\s*$') {
            $found += 'the called workflow declares no experimental input: the publisher has no way to ask for the feed'
        }
        # A manual dispatch never sets it.
        $dispatch = Get-TriggerBlock -Text $Text -Key 'workflow_dispatch'
        if ($dispatch -match '(?m)^ {4,6}experimental:\s*$') {
            $found += 'the manual dispatch declares an experimental input: a manual test build must not write the feed'
        }
        if (-not $info.Jobs.ContainsKey('sign')) { return ($found + 'the workflow has no sign job') }
        $sign = $info.Jobs['sign']
        # The key is an environment secret of the `test-build` environment (#234), whose deployment
        # policy allows the `main` branch alone: the sign job names it, and GitHub refuses the job from
        # any other ref whatever the file says. The name is the whole rule the file can carry.
        $envs = @()
        foreach ($line in ($sign -split "`n")) {
            if ($line -match '^ {4}environment:\s*(.+)$') { $envs += (Get-ScalarValue $line) }
        }
        if ($envs.Count -ne 1) {
            $found += "the sign job declares $($envs.Count) environments: the signing key is an environment secret, so the job names one, test-build"
        } elseif ($envs[0] -cne 'test-build') {
            $found += "the sign job runs in the environment [$($envs[0])], not [test-build]"
        }
        # The step that writes the feed: exactly one, and it runs only when the input is set.
        $writers = @()
        foreach ($step in @(Get-WorkflowSteps $sign)) {
            if ((Get-StepRunAll $step) -match 'make-update-manifest\.ps1') { $writers += $step }
        }
        if ($writers.Count -ne 1) {
            $found += "the sign job has $($writers.Count) steps that write the feed, it has one"
        } else {
            $guard = Get-StepKeyValue -Step $writers[0] -Key 'if'
            if ($guard -notmatch 'inputs\.experimental') {
                $found += "the step that writes the feed is not guarded by the experimental input: [$guard]"
            }
            if ($guard -notmatch '==\s*true') {
                $found += "the step that writes the feed is not guarded by the experimental input being true: [$guard]"
            }
        }
        # The signed artifact carries the feed.
        $paths = @()
        foreach ($u in @(Get-WorkflowSteps $sign | Where-Object { $_ -match 'uses:\s*actions/upload-artifact' })) {
            $paths += @((Get-StepBlock -Step $u -Key 'path') -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne '' })
        }
        if ($paths -cnotcontains 'dist/latest.json') {
            $found += 'the signed artifact does not carry dist/latest.json: the publisher downloads the feed from it'
        }
        # The sign job reads the manifest script and the changelog the script needs.
        $checkouts = @(Get-WorkflowSteps $sign | Where-Object { $_ -match 'uses:\s*actions/checkout' })
        if ($checkouts.Count -ne 1) {
            $found += "the sign job has $($checkouts.Count) checkouts, it has one"
        } else {
            $sparse = @((Get-StepBlock -Step $checkouts[0] -Key 'sparse-checkout') -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne '' })
            foreach ($p in @('tools/make-update-manifest.ps1', 'tools/changelog.ps1', 'CHANGELOG.md', 'changelog.d')) {
                if ($sparse -cnotcontains $p) { $found += "the sign job does not check out [$p]: the manifest script needs it" }
            }
        }
        # The only job that names the key is the sign job (#432): the job that names the `test-build`
        # environment, and no other. A count over the whole file cannot say which job reads it: a read
        # moved into the build job counts the same as the one in the sign job, and the build job runs
        # the project's own code.
        $readers = @()
        foreach ($name in $info.Jobs.Keys) {
            if ($info.Jobs[$name] -match 'secrets\.UPDATE_SIGNING_KEY') { $readers += $name }
        }
        if ($readers.Count -ne 1 -or $readers[0] -cne 'sign') {
            $found += "the update signing key is named by the job(s) [$($readers -join ', ')]: only [sign], the job that names the test-build environment, may name it"
        }
        return $found
    }

    # Finding 3: the dev version is the UTC time of the build, not the run number. The run number
    # restarts in every workflow, so a build made later could be the older version, and a PC on the
    # newer one would ignore the older one.
    function Get-VersionViolations {
        param([string]$Text)
        $found = @()
        $info = Get-WorkflowJobsFromText $Text
        if (-not $info.Jobs.ContainsKey('build')) { return @('the workflow has no build job') }
        $step = $null
        foreach ($s in @(Get-WorkflowSteps $info.Jobs['build'])) {
            if ($s -match 'name: Set the dev version') { $step = $s; break }
        }
        if ($null -eq $step) { return @('the build job has no step that sets the dev version') }
        $run = Get-StepRun $step
        if ($run -match 'GITHUB_RUN_NUMBER') {
            $found += 'the dev version uses the run number: it restarts in every workflow, so a build made later can be the older version'
        }
        if ($run -notmatch 'UtcNow') {
            $found += 'the dev version is not the UTC time: the timestamp is the one number every workflow shares'
        }
        if ($run -notmatch 'yyyyMMddHHmmss') {
            $found += 'the dev version has no timestamp format: it is yyyyMMddHHmmss, a number with no leading zero'
        }
        if ($run -notmatch '\[\s*int\s*\]\s*\$Matches\[3\]\s*\+\s*1') {
            $found += 'the dev version is not the next patch of the release it follows'
        }
        return $found
    }

    # Finding 4: no job downloads an artifact and then checks out into the same workspace: the
    # checkout wipes the folder the download wrote into.
    function Get-WorkspaceViolations {
        param([string]$Text)
        $found = @()
        $info = Get-WorkflowJobsFromText $Text
        foreach ($name in $info.Jobs.Keys) {
            $steps = @(Get-WorkflowSteps $info.Jobs[$name])
            $downloaded = -1
            for ($i = 0; $i -lt $steps.Count; $i++) {
                if ($steps[$i] -match 'uses:\s*actions/download-artifact') { $downloaded = $i; break }
            }
            if ($downloaded -lt 0) { continue }
            for ($i = $downloaded + 1; $i -lt $steps.Count; $i++) {
                if ($steps[$i] -match 'uses:\s*actions/checkout') {
                    $found += "job [$name] checks out after it downloaded an artifact: the checkout wipes the folder the download wrote into"
                }
            }
        }
        return $found
    }

    # The order the tray uses. The tray compares semver versions with the semver crate
    # (app/src-tauri/src/update/rules.rs: core(release) > core(current)), which follows semver
    # 2.0.0 section 11: the three numbers compare as integers, a version without a pre-release
    # outranks one with it, and the pre-release identifiers compare one by one, a numeric identifier
    # as a number and below an alphanumeric one.
    function Parse-SemverVersion {
        param([string]$Version)
        $m = [regex]::Match($Version, '^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$')
        if (-not $m.Success) { throw "not a version: $Version" }
        return [pscustomobject]@{
            Major = [bigint]$m.Groups[1].Value
            Minor = [bigint]$m.Groups[2].Value
            Patch = [bigint]$m.Groups[3].Value
            Pre   = $m.Groups[4].Value
        }
    }
    function Compare-PreRelease {
        param([string]$Left, [string]$Right)
        $aParts = @($Left -split '\.')
        $bParts = @($Right -split '\.')
        $len = [Math]::Min($aParts.Count, $bParts.Count)
        for ($i = 0; $i -lt $len; $i++) {
            $a = $aParts[$i]
            $b = $bParts[$i]
            if ($a -ceq $b) { continue }
            $aNum = ($a -match '^\d+$')
            $bNum = ($b -match '^\d+$')
            if ($aNum -and $bNum) {
                $ai = [bigint]$a
                $bi = [bigint]$b
                if ($ai -ne $bi) { return ($ai - $bi) }
                continue
            }
            if ($aNum) { return -1 }
            if ($bNum) { return 1 }
            $c = [string]::Compare($a, $b, [System.StringComparison]::Ordinal)
            if ($c -ne 0) { return $c }
        }
        return ($aParts.Count - $bParts.Count)
    }
    function Compare-SemverVersion {
        # The parameters are not named $a and $b: PowerShell does not tell a local from a parameter
        # by case, so a local $a would be the [string] parameter $A and would turn the parsed
        # version into its text.
        param([string]$Left, [string]$Right)
        $a = Parse-SemverVersion $Left
        $b = Parse-SemverVersion $Right
        if ($a.Major -ne $b.Major) { return ($a.Major - $b.Major) }
        if ($a.Minor -ne $b.Minor) { return ($a.Minor - $b.Minor) }
        if ($a.Patch -ne $b.Patch) { return ($a.Patch - $b.Patch) }
        $aPre = (-not [string]::IsNullOrEmpty($a.Pre))
        $bPre = (-not [string]::IsNullOrEmpty($b.Pre))
        if ($aPre -and -not $bPre) { return -1 }
        if ($bPre -and -not $aPre) { return 1 }
        if ($aPre -and $bPre) { return (Compare-PreRelease -Left $a.Pre -Right $b.Pre) }
        return 0
    }

    # The rules of experimental.yml, each one a reason a publish would be unsafe, or would not be the
    # publish it says it is:
    #   - it runs by hand only (workflow_dispatch): no push, no schedule, no pull request;
    #   - every job checks that the run is from main, so nothing is signed or published from a branch;
    #   - every third-party action is pinned to a full commit SHA;
    #   - the token is read-only everywhere but the publish job, which is the only one that writes;
    #   - the publish job runs no project code, and checks out only the manifest script and the changelog;
    #   - the release is the rolling `experimental` pre-release: never a v* tag, never the latest one;
    #   - the installer and its signature are uploaded before latest.json, so the feed never names a
    #     file that is not up yet.
    function Get-ExperimentalViolations {
        param([string]$Text)
        $found = @()
        $info = Get-WorkflowJobsFromText $Text
        $lines = @($info.Text -split "`n")

        # The triggers: the on: block, at column 0, exactly once.
        $onAt = @()
        for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^on:\s*(#.*)?$') { $onAt += $i } }
        if ($onAt.Count -ne 1) {
            $found += "the on: block was found $($onAt.Count) times at column 0, not exactly once: the guard does not know what triggers the workflow"
            return $found
        }
        $triggers = @()
        for ($i = $onAt[0] + 1; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match '^\S') { break }
            if ($lines[$i] -match '^ {2}([A-Za-z_-]+):') { $triggers += $Matches[1] }
        }
        if ($triggers.Count -ne 1 -or $triggers[0] -cne 'workflow_dispatch') {
            $found += "the workflow triggers on [$($triggers -join ', ')], not on [workflow_dispatch] alone: a push, a schedule or a pull request would publish without a person"
        }

        # Every job is main only.
        foreach ($name in $info.Jobs.Keys) {
            $job = $info.Jobs[$name]
            if ($job -notmatch '(?m)^ {4}if:.*github\.ref\s*==\s*[''"]refs/heads/main[''"]') {
                $found += "job [$name] does not check that the run is from main: it needs the guard github.ref == 'refs/heads/main'"
            }
        }

        # Every third-party action is pinned to a full commit SHA. A workflow of this repository is
        # not an action: it names no ref and is read from the commit that runs.
        foreach ($line in $lines) {
            if ($line -match '^\s*(?:-\s+)?uses:\s*(\S+)') {
                $u = $Matches[1]
                if ($u -like './*') { continue }
                if ($u -notmatch '^[^@\s]+@[0-9a-f]{40}$') {
                    $found += "the action [$u] is not pinned to a full commit SHA"
                }
            }
        }

        # The permissions: the top level is read-only, the build job is read-only, and only the
        # publish job writes the release. A job with no block of its own inherits the top level one.
        $top = @(Get-PermissionsBlock -Text $info.Text -KeyIndent 0 -EntryIndent 2)
        if ($top.Count -eq 0) {
            $found += 'the workflow holds no top-level permissions block'
        } else {
            foreach ($blk in $top) {
                if ($blk.Kind -ne 'map') { $found += 'the top-level permissions block is not a map of keys'; continue }
                foreach ($e in $blk.Entries) {
                    if ($e.Key -cne 'contents' -or $e.Value -cne 'read') {
                        $found += "the top level holds [$($e.Key): $($e.Value)], not [contents: read]: every job may hold the token's write"
                    }
                }
            }
        }
        foreach ($name in $info.Jobs.Keys) {
            $want = if ($name -ceq 'publish') { 'write' } else { 'read' }
            $own = @(Get-PermissionsBlock -Text $info.Jobs[$name] -KeyIndent 4 -EntryIndent 6)
            if ($own.Count -eq 0) {
                if ($name -ceq 'publish') {
                    $found += 'the publish job holds no permissions block of its own: it could not write the release'
                } elseif ($top.Count -eq 0) {
                    $found += "job [$name] holds no permissions block of its own, and there is no top-level block to inherit"
                }
                continue
            }
            foreach ($blk in $own) {
                if ($blk.Kind -ne 'map') { $found += "the permissions block of job [$name] is not a map of keys"; continue }
                foreach ($e in $blk.Entries) {
                    if ($e.Key -cne 'contents') {
                        $found += "job [$name] holds the permission [$($e.Key)]: only contents may be held"
                        continue
                    }
                    if ($want -ceq 'write') {
                        if ($e.Value -cne 'write') { $found += "job [$name] holds [contents: $($e.Value)], not [contents: write]" }
                    } elseif ($e.Value -cne 'read') {
                        $found += "job [$name] holds [contents: $($e.Value)], not [contents: read]"
                    }
                }
            }
        }

        # The release: the rolling `experimental` pre-release, and never a v* tag.
        foreach ($line in $lines) {
            if ($line -match 'gh\s+release\s+([a-z-]+)\s+(\S+)') {
                $tag = $Matches[2].Trim('"', "'")
                if ($tag -cne 'experimental') {
                    $found += "the release command names the tag [$tag], not [experimental]: a v* tag would fire release.yml"
                }
            }
        }
        if ($info.Text -match 'releases/download/v') {
            $found += 'the workflow points at a v* release: the experimental feed is the `experimental` pre-release'
        }

        # The publish job: no project code and no checkout at all. It holds the write token, so it
        # reads the artifact the signing job made and nothing else.
        if (-not $info.Jobs.ContainsKey('publish')) {
            $found += 'the workflow has no publish job'
            return $found
        }
        $publish = $info.Jobs['publish']
        foreach ($step in @(Get-WorkflowSteps $publish)) {
            $run = Get-StepRunAll $step
            if ($run -match '(?m)^\s*(npm|npx|cargo|node|yarn|pnpm|python)\b') {
                $found += "the publish job runs project code: [$($Matches[1])]"
            }
            if ($run -match '(?i)tools[/\\]') {
                $found += 'the publish job names a project script: it reads the artifact it downloaded and nothing else'
            }
        }
        $checkouts = @(Get-WorkflowSteps $publish | Where-Object { $_ -match 'uses:\s*actions/checkout' })
        if ($checkouts.Count -ne 0) {
            $found += "the publish job has $($checkouts.Count) checkouts, it has none: the job that holds the write token runs no project code"
        }
        # The environment: the write token is behind a door only main may open.
        foreach ($v in @(Get-EnvironmentViolations $Text)) { $found += $v }

        # The release is a pre-release, and never the latest one: GitHub's `latest` is the stable
        # feed, and a dev build there would be offered to every PC.
        if ($publish -notmatch 'gh release create[^\r\n]*--prerelease') { $found += 'the release is not created as a pre-release' }
        if ($publish -notmatch 'gh release edit[^\r\n]*--prerelease') { $found += 'the release is not kept a pre-release' }
        foreach ($line in ($publish -split "`n")) {
            if ($line -match '--latest(?!=false)') {
                $found += "the publish job marks the release as the latest one: [$($line.Trim())]"
            }
        }

        # The uploads, in the order they run: the installer and its signature first, the feed last.
        $uploads = @()
        foreach ($step in @(Get-WorkflowSteps $publish)) {
            foreach ($line in ((Get-StepRunAll $step) -split "`n")) {
                if ($line -match 'gh\s+release\s+upload\s+\S+\s+(\S+)') { $uploads += $Matches[1].Trim('"', "'") }
            }
        }
        $installerAt = -1
        $sigAt = -1
        $feedAt = -1
        for ($i = 0; $i -lt $uploads.Count; $i++) {
            $u = $uploads[$i]
            if ($u -match '\.exe$') { if ($installerAt -ge 0) { $found += 'the installer is uploaded twice' }; $installerAt = $i }
            elseif ($u -match '\.exe\.sig$') { if ($sigAt -ge 0) { $found += 'the signature is uploaded twice' }; $sigAt = $i }
            elseif ($u -match 'latest\.json$') { if ($feedAt -ge 0) { $found += 'latest.json is uploaded twice' }; $feedAt = $i }
        }
        if ($installerAt -lt 0) { $found += 'the installer is not uploaded' }
        if ($sigAt -lt 0) { $found += 'the signature is not uploaded' }
        if ($feedAt -lt 0) { $found += 'latest.json is not uploaded' }
        if ($installerAt -ge 0 -and $feedAt -ge 0 -and $installerAt -gt $feedAt) {
            $found += 'the installer is uploaded after latest.json: the feed would name a file that is not up yet'
        }
        if ($sigAt -ge 0 -and $feedAt -ge 0 -and $sigAt -gt $feedAt) {
            $found += 'the signature is uploaded after latest.json: the feed would name a file that is not up yet'
        }
        if ($feedAt -ge 0 -and $feedAt -ne ($uploads.Count - 1)) {
            $found += 'latest.json is not the last upload: the feed must be written after the files it names'
        }

        # The publisher never reads the key itself (#432). Its one mention is the name it passes to the
        # called workflow, in that job's secrets: block: a reusable workflow receives a secret only when
        # its caller names it. A read anywhere else in the file (a job's env:, a step's env:, a run:)
        # is a violation, so the job that holds the write token can never read the key.
        foreach ($name in $info.Jobs.Keys) {
            $job = $info.Jobs[$name]
            if ($job -notmatch 'secrets\.UPDATE_SIGNING_KEY') { continue }
            $passed = Get-JobPassedSecrets $job
            $rest = if ($passed) { $job.Replace($passed, '') } else { $job }
            if ($rest -match 'secrets\.UPDATE_SIGNING_KEY') {
                $found += "job [$name] reads secrets.UPDATE_SIGNING_KEY outside the secrets: block it passes to the reusable workflow: only the called sign job, in its environment, may read the key"
            }
        }
        return $found
    }

    Test-Case 'experimental workflow: the real experimental.yml passes every rule' {
        $raw = (Get-Content -LiteralPath $experimentalPath -Raw) -replace "`r`n", "`n"
        $v = @(Get-ExperimentalViolations $raw)
        Assert-Equal $v.Count 0 "the real experimental.yml has no violation:`n$($v -join "`n")"
        # The guard is not passing because it reads nothing: the workflow it reads is the one that is
        # there.
        Assert-True ($raw.Contains('name: Experimental build')) 'the file is the experimental workflow'
        Assert-True ($raw.Contains('uses: ./.github/workflows/test-build.yml')) 'the build is test-build.yml''s'
    }
    # The broken copies: the real workflow with one thing broken each. Every one of them must be a
    # violation: a rule that reads nothing would pass them all.
    function Get-ExperimentalBreakages {
        $cases = [ordered]@{
            'a push trigger'                = { param($t) $t.Replace("on:`n  workflow_dispatch:", "on:`n  push:`n    branches:`n      - main`n  workflow_dispatch:") }
            'a schedule trigger'            = { param($t) $t.Replace("on:`n  workflow_dispatch:", "on:`n  schedule:`n    - cron: '0 3 * * *'`n  workflow_dispatch:") }
            'a pull_request trigger'        = { param($t) $t.Replace("on:`n  workflow_dispatch:", "on:`n  pull_request:`n  workflow_dispatch:") }
            'no main guard on the publish job' = { param($t) $t.Replace("    needs: build`n    if: github.ref == 'refs/heads/main'`n", "    needs: build`n") }
            'no main guard on the build job' = { param($t) $t.Replace("    if: github.ref == 'refs/heads/main'`n    permissions:`n      contents: read`n", "    permissions:`n      contents: read`n") }
            'an action that is not pinned'  = { param($t) $t.Replace('actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333', 'actions/download-artifact@v4') }
            'a write in the build job'      = { param($t) $t.Replace("    if: github.ref == 'refs/heads/main'`n    permissions:`n      contents: read`n", "    if: github.ref == 'refs/heads/main'`n    permissions:`n      contents: write`n") }
            'a write at the top level'      = { param($t) $t.Replace("permissions:`n  contents: read`n", "permissions:`n  contents: write`n") }
            'no write in the publish job'   = { param($t) $t.Replace("      contents: write # the only job that can write to the release", "      contents: read") }
            'no environment on the publish job' = { param($t) $t.Replace("    environment: experimental`n", '') }
            'another environment on the publish job' = { param($t) $t.Replace("    environment: experimental`n", "    environment: release`n") }
            'the key read in the publish job' = { param($t) $t.Replace("  publish:`n    needs: build`n", "  publish:`n    needs: build`n    env:`n      UPDATE_SIGNING_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n") }
            'a v* tag'                      = { param($t) $t.Replace('gh release upload experimental', 'gh release upload v0.9.1') }
            'no --prerelease on the create' = { param($t) $t.Replace('gh release create experimental --prerelease --latest=false', 'gh release create experimental --latest=false') }
            'no --prerelease on the edit'   = { param($t) $t.Replace('gh release edit experimental --prerelease --latest=false', 'gh release edit experimental --latest=false') }
            'the release marked as the latest' = { param($t) $t.Replace('--latest=false', '--latest') }
            'npm in the publish job'        = { param($t) $t.Replace("      - name: The four files are there`n", "      - name: Install the app`n        shell: pwsh`n        run: npm ci`n`n      - name: The four files are there`n") }
            'a checkout in the publish job' = { param($t) $t.Replace("      - name: The four files are there`n", "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`n`n      - name: The four files are there`n") }
            'the manifest script in the publish job' = { param($t) $t.Replace("      - name: The four files are there`n", "      - name: Write latest.json`n        shell: pwsh`n        run: pwsh -NoProfile -File tools/make-update-manifest.ps1 -Version 0.9.1-dev.1 -SigFile dist/setup.sig -OutFile dist/latest.json`n`n      - name: The four files are there`n") }
            'latest.json uploaded first'    = { param($t) $t.Replace("          gh release upload experimental dist/latest.json --clobber`n          if (`$LASTEXITCODE -ne 0) { throw 'latest.json could not be uploaded' }`n", '').Replace("          gh release upload experimental `"dist/canvas-rgb-setup-`$env:VERSION.exe`" --clobber`n", "          gh release upload experimental dist/latest.json --clobber`n          gh release upload experimental `"dist/canvas-rgb-setup-`$env:VERSION.exe`" --clobber`n") }
            'the signature uploaded last'   = { param($t) $t.Replace("          gh release upload experimental `"dist/canvas-rgb-setup-`$env:VERSION.exe.sig`" --clobber`n          if (`$LASTEXITCODE -ne 0) { throw 'the signature could not be uploaded' }`n", '').Replace("          gh release upload experimental dist/latest.json --clobber`n", "          gh release upload experimental dist/latest.json --clobber`n          gh release upload experimental `"dist/canvas-rgb-setup-`$env:VERSION.exe.sig`" --clobber`n") }
        }
        return $cases
    }

    Test-Case 'experimental workflow: every rule catches a broken copy' {
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $experimentalPath -Raw)).Text
        $cases = Get-ExperimentalBreakages
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-ExperimentalViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-ExperimentalViolations $base).Count 0 "the unmutated workflow has none:`n$(@(Get-ExperimentalViolations $base) -join "`n")"
    }
    Test-Case 'experimental workflow: the build is test-build.yml''s, and the two agree' {
        $experimental = Get-Content -LiteralPath $experimentalPath -Raw
        $testBuild = Get-Content -LiteralPath $testBuildPath -Raw
        # The publisher calls the test build, and passes the key to it.
        Assert-True ($experimental.Contains('uses: ./.github/workflows/test-build.yml')) 'the publisher calls the test build'
        Assert-True ($experimental.Contains('UPDATE_SIGNING_KEY: ${{ secrets.UPDATE_SIGNING_KEY }}')) 'the key is passed to the called workflow'
        Assert-True ($experimental.Contains('canvas-rgb-test-build-${{ needs.build.outputs.version }}')) 'the signed build is fetched by name'
        # The test build is callable, and says what the caller may pass and what the caller gets.
        Assert-True ($testBuild -match '(?m)^on:\s*$') 'the test build has an on: block'
        Assert-True ($testBuild -match '(?m)^ {2}workflow_dispatch:\s*$') 'the test build still runs by hand'
        Assert-True ($testBuild -match '(?m)^ {2}workflow_call:\s*$') 'the test build is callable'
        # The key is an environment secret: the job names the environment, and the caller only names
        # the secret a reusable workflow must be given (#234).
        Assert-True ($testBuild -match '(?m)^ {4}environment: test-build\s*$') 'the sign job runs in the test-build environment'
        $call = Get-TriggerBlock -Text $testBuild -Key 'workflow_call'
        Assert-True ($call -match '(?m)^ {6}UPDATE_SIGNING_KEY:\s*$') 'the called workflow names the secret the caller passes'
        Assert-True ($call -match '(?m)^ {8}required: true\s*$') 'a caller that forgets it fails the run'
        Assert-True ($testBuild -match '(?ms)^ {4}outputs:\s*\r?\n {6}version:.*?\r?\n {8}value: \$\{\{ jobs\.build\.outputs\.version \}\}') 'the called workflow gives the caller the version it signed'
        Assert-True ($testBuild -match '(?m)^ {6}version: \$\{\{ steps\.version\.outputs\.version \}\}') 'the build job outputs the version'
        # The key is named by the sign job alone: the job that names the test-build environment (#432).
        # The job names are read one at a time, because a count over the whole file cannot tell a second
        # read in another job from the one in the sign job.
        $jobs = (Get-WorkflowJobsFromText $testBuild).Jobs
        $readers = @($jobs.Keys | Where-Object { $jobs[$_] -match 'secrets\.UPDATE_SIGNING_KEY' })
        Assert-Equal ($readers -join ',') 'sign' 'only the sign job names the key'
        Assert-True ($jobs['sign'] -match '(?m)^ {4}environment: test-build\s*$') 'the job that names the key is the one in the test-build environment'
        # The publisher names the key only to pass it to the called workflow, in that job's secrets: block.
        $pubJobs = (Get-WorkflowJobsFromText $experimental).Jobs
        Assert-True ((Get-JobPassedSecrets $pubJobs['build']) -match 'UPDATE_SIGNING_KEY: \$\{\{ secrets\.UPDATE_SIGNING_KEY \}\}') 'the build job passes the key name to the called workflow'
        Assert-Equal (Get-JobPassedSecrets $pubJobs['publish']) '' 'the publish job passes no secret'
        # The two workflows never cancel each other: the called workflow's group names the calling
        # workflow, and a manual test build and a publish are two different names.
        Assert-True ($testBuild -match '(?m)^ {2}group: \$\{\{ github\.workflow \}\}-test-build\s*$') 'the test build''s concurrency group names the calling workflow'
        Assert-True ($experimental -match '(?m)^ {2}group: experimental\s*$') 'the publisher''s own group is experimental'
        Assert-True ($experimental -match '(?m)^ {2}cancel-in-progress: false\s*$') 'a newer publish waits for the older one'
    }
    Test-Case 'manifest: the experimental mode writes the dev version, the Unreleased notes and the experimental address' {
        $r = Invoke-Experimental
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.Manifest.version '0.9.1-dev.42' 'the manifest carries the dev version'
        Assert-Equal $r.Manifest.platforms.'windows-x86_64'.url 'https://github.com/iAmChumby/canvas-rgb/releases/download/experimental/canvas-rgb-setup-0.9.1-dev.42.exe' 'the address is the asset of the experimental release'
        Assert-Equal $r.Manifest.platforms.'windows-x86_64'.signature 'dW50cnVzdGVkIGNvbW1lbnQ6IHNpZw==' 'the signature is the .sig contents'
        # The notes are the changelog's Unreleased section: what has not been released yet.
        Assert-Equal $r.Manifest.notes "### Added`n`n- Not released yet." 'the notes are the Unreleased section'
        Assert-True (-not $r.Manifest.notes.Contains('Updates install themselves')) 'no other version''s notes'
    }
    Test-Case 'manifest: the experimental mode takes the address it is given' {
        $r = Invoke-Experimental -Url 'https://github.com/iAmChumby/canvas-rgb/releases/download/experimental/canvas-rgb-setup-0.9.1-dev.42.exe' -Name 'expurl'
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.Manifest.platforms.'windows-x86_64'.url 'https://github.com/iAmChumby/canvas-rgb/releases/download/experimental/canvas-rgb-setup-0.9.1-dev.42.exe' 'the address is the one it was given'
    }
    Test-Case 'manifest: the experimental mode refuses a version that is not a dev version' {
        $r = Invoke-Experimental -Version '0.9.1' -Name 'expstable'
        Assert-True ($r.Exit -ne 0) 'a stable version is refused in the experimental mode'
        Assert-True ($r.Err -match 'dev version') "the message says why: $($r.Err)"
    }
    Test-Case 'manifest: the stable mode still refuses a dev version' {
        # The stable feed never carries a pre-release: the two modes are separate, and the stable one
        # is unchanged.
        $ErrorActionPreference = 'Continue'
        $out = Join-Path $dir 'dev-stable.json'
        & $ps -NoProfile -File $script -Version 0.9.1-dev.42 -SigFile $sig -ChangelogFile $changelog -OutFile $out 2>&1 | Out-Null
        Assert-True ($LASTEXITCODE -ne 0) 'a dev version is refused without -Experimental'
        Assert-True (-not (Test-Path -LiteralPath $out)) 'no file'
    }
    Test-Case 'manifest: the experimental mode says what it is when the changelog has nothing new' {
        # An empty Unreleased section (right after a release) is not an error: the feed still says
        # what the build is.
        $empty = Join-Path $dir 'EMPTYUNRELEASED-CHANGELOG.md'
        [System.IO.File]::WriteAllText($empty, (@('# Changelog', '', '## [Unreleased]', '', '## [0.1.1] - 2026-11-02', '', '- Released.', '', '[0.1.1]: https://example.invalid/tag') -join "`n"), (New-Object System.Text.UTF8Encoding($false)))
        $r = Invoke-Experimental -ChangelogPath $empty -Name 'expempty'
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.Manifest.notes 'Experimental build 0.9.1-dev.42.' 'the notes say what the build is'
    }
    Test-Case 'manifest: the experimental notes hold the waiting changelog fragments (#694)' {
        $fragRoot = Join-Path $dir 'exp-fragments'
        New-Item -ItemType Directory -Path (Join-Path $fragRoot 'changelog.d') -Force | Out-Null
        $utf8 = New-Object System.Text.UTF8Encoding($false)
        $log = Join-Path $fragRoot 'CHANGELOG.md'
        [System.IO.File]::WriteAllText($log, (@('# Changelog', '', '## [Unreleased]', '', '## [0.1.1] - 2026-11-02', '', '- Released.', '', '[0.1.1]: https://example.invalid/tag') -join "`n"), $utf8)
        [System.IO.File]::WriteAllText((Join-Path $fragRoot 'changelog.d\694.fixed.md'), "- A waiting fix. (#694)`n", $utf8)
        $r = Invoke-Experimental -ChangelogPath $log -Name 'expfragments'
        Assert-Equal $r.Exit 0 "exit: $($r.Err)"
        Assert-Equal $r.Manifest.notes "### Fixed`n`n- A waiting fix. (#694)" 'the fragment is in the notes'
        [System.IO.File]::WriteAllText((Join-Path $fragRoot 'changelog.d\bad.md'), "- Bad name.`n", $utf8)
        $r = Invoke-Experimental -ChangelogPath $log -Name 'expbadfragment'
        Assert-True ($r.Exit -ne 0) 'a misnamed fragment is refused, never dropped'
    }
    Test-Case 'manifest: the experimental mode refuses a changelog with no Unreleased section' {
        $noUnreleased = Join-Path $dir 'NOUNRELEASED-CHANGELOG.md'
        [System.IO.File]::WriteAllText($noUnreleased, (@('# Changelog', '', '## [0.1.1] - 2026-11-02', '', '- Released.', '', '[0.1.1]: https://example.invalid/tag') -join "`n"), (New-Object System.Text.UTF8Encoding($false)))
        $r = Invoke-Experimental -ChangelogPath $noUnreleased -Name 'expnounreleased'
        Assert-True ($r.Exit -ne 0) 'a changelog with no Unreleased section is refused'
        Assert-True ($r.Err -match 'Unreleased') "the message says why: $($r.Err)"
    }

    Test-Case 'experimental workflow: the job that writes the release is behind the experimental environment' {
        $raw = (Get-Content -LiteralPath $experimentalPath -Raw) -replace "`r`n", "`n"
        $v = @(Get-EnvironmentViolations $raw)
        Assert-Equal $v.Count 0 "the real experimental.yml has no violation:`n$($v -join "`n")"
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $experimentalPath -Raw)).Text
        $cases = [ordered]@{
            'no environment on the publish job'     = { param($t) $t.Replace("    environment: experimental`n", '') }
            'another environment on the publish job' = { param($t) $t.Replace("    environment: experimental`n", "    environment: release`n") }
            'the environment on the build job'       = { param($t) $t.Replace("    environment: experimental`n", '').Replace("  build:`n", "  build:`n    environment: experimental`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-EnvironmentViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-EnvironmentViolations $base).Count 0 "the unmutated workflow has none:`n$(@(Get-EnvironmentViolations $base) -join "`n")"
    }

    Test-Case 'experimental workflow: the job that holds the write token runs no project code' {
        $raw = (Get-Content -LiteralPath $experimentalPath -Raw) -replace "`r`n", "`n"
        $v = @(Get-PublishCodeViolations $raw)
        Assert-Equal $v.Count 0 "the real experimental.yml has no violation:`n$($v -join "`n")"
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $experimentalPath -Raw)).Text
        $cases = [ordered]@{
            'a checkout in the publish job'         = { param($t) $t.Replace("      - name: The four files are there`n", "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`n`n      - name: The four files are there`n") }
            'the manifest script in the publish job' = { param($t) $t.Replace("      - name: The four files are there`n", "      - name: Write latest.json`n        shell: pwsh`n        run: pwsh -NoProfile -File tools/make-update-manifest.ps1 -Version 0.9.1-dev.1 -SigFile dist/setup.sig -OutFile dist/latest.json`n`n      - name: The four files are there`n") }
            'npm in the publish job'                = { param($t) $t.Replace("      - name: The four files are there`n", "      - name: Install the app`n        shell: pwsh`n        run: npm ci`n`n      - name: The four files are there`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-PublishCodeViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-PublishCodeViolations $base).Count 0 "the unmutated workflow has none:`n$(@(Get-PublishCodeViolations $base) -join "`n")"
    }

    Test-Case 'test build: the feed is written by the sign job, and only for an experimental publish' {
        $raw = (Get-Content -LiteralPath $testBuildPath -Raw) -replace "`r`n", "`n"
        $v = @(Get-TestBuildViolations $raw)
        Assert-Equal $v.Count 0 "the real test-build.yml has no violation:`n$($v -join "`n")"
        # The publisher asks for the feed, and it runs no project script of its own.
        $experimental = (Get-Content -LiteralPath $experimentalPath -Raw) -replace "`r`n", "`n"
        Assert-True ($experimental -match '(?ms)^ {4}with:\s*\r?\n {6}experimental:\s*true\s*$') 'the publisher passes the experimental input'
        Assert-True (-not $experimental.Contains('make-update-manifest.ps1')) 'the publisher runs no project script'
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $testBuildPath -Raw)).Text
        $cases = [ordered]@{
            'the feed is written by every test build' = { param($t) $t.Replace("        if: inputs.experimental == true`n", '') }
            'the input is not declared'               = { param($t) $t.Replace("      experimental:`n", '') }
            'a manual dispatch can set it'            = { param($t) $t.Replace("  workflow_dispatch:`n", "  workflow_dispatch:`n    inputs:`n      experimental:`n        type: boolean`n") }
            'the feed is not in the artifact'         = { param($t) $t.Replace("            dist/latest.json`n", '') }
            'the manifest script is not checked out'  = { param($t) $t.Replace("            tools/make-update-manifest.ps1`n", '') }
            'no environment on the sign job'          = { param($t) $t.Replace("    environment: test-build`n", '') }
            'another environment on the sign job'     = { param($t) $t.Replace("    environment: test-build`n", "    environment: release`n") }
            'the key moved to the build job'          = { param($t) $t.Replace("        env:`n          TAURI_SIGNING_PRIVATE_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n          TAURI_SIGNING_PRIVATE_KEY_PASSWORD: `"`"`n", "        env:`n          TAURI_SIGNING_PRIVATE_KEY_PASSWORD: `"`"`n").Replace("      - name: Set the dev version (this runner only)`n        id: version`n", "      - name: Set the dev version (this runner only)`n        id: version`n        env:`n          TAURI_SIGNING_PRIVATE_KEY: `${{ secrets.UPDATE_SIGNING_KEY }}`n") }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-TestBuildViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-TestBuildViolations $base).Count 0 "the unmutated workflow has none:`n$(@(Get-TestBuildViolations $base) -join "`n")"
    }

    Test-Case 'test build: the dev version is the UTC time, and a later one is a newer version' {
        $raw = (Get-Content -LiteralPath $testBuildPath -Raw) -replace "`r`n", "`n"
        $v = @(Get-VersionViolations $raw)
        Assert-Equal $v.Count 0 "the real test-build.yml has no violation:`n$($v -join "`n")"
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $testBuildPath -Raw)).Text
        $stamp = "`$stamp = [DateTime]::UtcNow.ToString('yyyyMMddHHmmss')"
        $cases = [ordered]@{
            'the run number comes back'   = { param($t) $t.Replace($stamp, "`$stamp = `$env:GITHUB_RUN_NUMBER") }
            'the local time comes back'    = { param($t) $t.Replace($stamp, "`$stamp = [DateTime]::Now.ToString('yyyyMMddHHmmss')") }
            'the format is not a number'   = { param($t) $t.Replace($stamp, "`$stamp = [DateTime]::UtcNow.ToString('yyyy-MM-dd-HH-mm-ss')") }
            'the patch is not the next one' = { param($t) $t.Replace('+ 1)-dev.', ')-dev.') }
        }
        foreach ($k in $cases.Keys) {
            $mutated = & $cases[$k] $base
            Assert-True ($mutated -ne $base) "case [$k] changed the workflow text"
            $v = @(Get-VersionViolations $mutated)
            Assert-True ($v.Count -gt 0) "case [$k] is a violation:`n$($v -join "`n")"
        }
        Assert-Equal @(Get-VersionViolations $base).Count 0 "the unmutated workflow has none:`n$(@(Get-VersionViolations $base) -join "`n")"

        # The step's own version line, run here: the version it builds is a dev version whose number
        # is the UTC time of the run.
        $info = Get-WorkflowJobsFromText (Get-Content -LiteralPath $testBuildPath -Raw)
        $step = $null
        foreach ($s in @(Get-WorkflowSteps $info.Jobs['build'])) {
            if ($s -match 'name: Set the dev version') { $step = $s; break }
        }
        Assert-True ($null -ne $step) 'the build job sets the dev version'
        $lines = @((Get-StepRun $step) -split "`n")
        $vAt = -1
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match '^\s*\$v\s*=') { $vAt = $i; break }
        }
        Assert-True ($vAt -gt 0) 'the step computes the version'
        $work = Join-Path $dir 'version-step'
        New-Item -ItemType Directory -Path $work -Force | Out-Null
        $cargo = @('[workspace]', 'members = []', '', '[workspace.package]', 'version = "0.9.0"') -join "`n"
        [System.IO.File]::WriteAllText((Join-Path $work 'Cargo.toml'), $cargo, (New-Object System.Text.UTF8Encoding($false)))
        [System.IO.File]::WriteAllText((Join-Path $work 'version.ps1'), (($lines[0..$vAt] -join "`n") + "`nWrite-Output `$v`n"), (New-Object System.Text.UTF8Encoding($false)))
        $p = Start-Process -FilePath $ps -ArgumentList @('-NoProfile', '-File', "`"$(Join-Path $work 'version.ps1')`"") -WorkingDirectory $work -NoNewWindow -Wait -PassThru -RedirectStandardOutput (Join-Path $work 'version.out') -RedirectStandardError (Join-Path $work 'version.err')
        Assert-Equal $p.ExitCode 0 "the version step runs: $(Get-Content -LiteralPath (Join-Path $work 'version.err') -Raw)"
        $version = (Get-Content -LiteralPath (Join-Path $work 'version.out') -Raw).Trim()
        Assert-True ($version -match '^\d+\.\d+\.\d+-dev\.\d{14}$') "the step builds a dev version with a 14-digit number: [$version]"
        Assert-Equal ($version -replace '-dev\..*$', '') '0.9.1' 'the dev version is the next patch of the release it follows'
        $number = $version -replace '.*-dev\.', ''
        Assert-True (-not $number.StartsWith('0')) 'the number has no leading zero, so semver compares it as a number'
        # Compare as times, not as 14-digit numbers: 20261116180759 and 20261116180800 are one second
        # apart but 41 apart as numbers, so a numeric tolerance failed whenever the run crossed a
        # minute (cause:timing-test).
        $built = [DateTime]::ParseExact($number, 'yyyyMMddHHmmss', [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]::AssumeUniversal -bor [Globalization.DateTimeStyles]::AdjustToUniversal)
        $skew = [Math]::Abs(([DateTime]::UtcNow - $built).TotalSeconds)
        Assert-True ($skew -le 30) "the number is the UTC time of the run: [$number] is $([int]$skew) s from now"
        # The order the tray uses: a later build is a newer version, whichever workflow made it.
        Assert-True ((Compare-SemverVersion '0.9.1-dev.20261106130000' '0.9.1-dev.20261106120000') -gt 0) 'a later timestamp is a newer version'
        Assert-True ((Compare-SemverVersion '0.9.1-dev.20261106130000' '0.9.1-dev.50') -gt 0) 'a timestamp is newer than any run number of the same build'
        Assert-True ((Compare-SemverVersion $version '0.9.0') -gt 0) 'a dev build is newer than the release it follows'
        Assert-True ((Compare-SemverVersion '0.9.1' $version) -gt 0) 'a release is newer than its own dev build'
    }

    Test-Case 'no workflow downloads an artifact and then checks out into the same workspace' {
        # The two workflows of this issue are read through the copies the suite was pointed at, the
        # rest are the real files.
        $paths = @($testBuildPath, $experimentalPath)
        $paths += @('release.yml', 'pages.yml', 'ci.yml') | ForEach-Object { Join-Path $PSScriptRoot "..\..\.github\workflows\$_" }
        foreach ($p in $paths) {
            $raw = (Get-Content -LiteralPath $p -Raw) -replace "`r`n", "`n"
            $v = @(Get-WorkspaceViolations $raw)
            Assert-Equal $v.Count 0 "$([System.IO.Path]::GetFileName($p)) has no violation:`n$($v -join "`n")"
        }
        # The broken copy: a checkout after the download wipes the folder the download wrote into.
        $base = (Get-WorkflowJobsFromText (Get-Content -LiteralPath $testBuildPath -Raw)).Text
        $mutated = $base.Replace("      - name: Checksum still matches`n", "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`n`n      - name: Checksum still matches`n")
        Assert-True ($mutated -ne $base) 'the mutation changed the workflow text'
        $v = @(Get-WorkspaceViolations $mutated)
        Assert-True ($v.Count -gt 0) "a checkout after the download is a violation:`n$($v -join "`n")"
    }
}
finally { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }

Complete-Tests 'UpdateManifest'
