$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# tools/check-signalrgb-batch.ps1 counts what a folder of effects needs (#1136). The effects here
# are written for this test, and the check is a stand-in that answers by the file's name.

$batch = Join-Path $PSScriptRoot '..\check-signalrgb-batch.ps1'
$dir = Join-Path ([IO.Path]::GetTempPath()) "canvas-rgb-batch-$PID"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$fake = "$dir-cli.ps1"

[IO.File]::WriteAllText((Join-Path $dir 'good.html'), '<script>ctx.fillRect(0,0,1,1); // ctx.drawImage(a)</script>')
[IO.File]::WriteAllText((Join-Path $dir 'draws.html'), '<script>ctx.drawImage(a); ctx.shadowBlur = 4; var x = list.filter(f);</script>')
[IO.File]::WriteAllText((Join-Path $dir 'throws.html'), '<script>ctx.drawImage(a); ctx.lineCap = "round"; secretName();</script>')
[IO.File]::WriteAllText((Join-Path $dir 'silent.html'), '<script>ok()</script>')
[IO.File]::WriteAllText($fake, @'
$leaf = Split-Path -Leaf $args[2]
if ($leaf -notmatch '^\d+\.html$') { exit 9 }
switch -Wildcard ([IO.File]::ReadAllText($args[2])) {
    '*fillRect*'   { '{ "frames": 120, "errors": [], "warnings": [] }'; exit 0 }
    '*filter(f)*'  { '{ "frames": 1, "errors": ["line 1, col 9: TypeError: not a function"], "warnings": ["line 1: x"] }'; exit 1 }
    '*secretName*' { Write-Error "line 1, col 70: Error: 'secretName' is not defined"; exit 1 }
    default        { exit 3 }
}
'@)

try {
    $script:out = (& $batch -Dir $dir -Cli $fake) -join "`n"

    Test-Case 'features are counted by how many effects use them, comments aside' {
        Assert-True ($out.Contains('| drawImage | 2 of 4 |')) $out
        Assert-True ($out.Contains('| shadows | 1 of 4 |')) $out
        Assert-True (-not $out.Contains('| filter |')) 'an array filter is not the canvas filter'
        Assert-True ($out.IndexOf('| drawImage |') -lt $out.IndexOf('| shadows |')) 'the most used comes first'
    }
    Test-Case 'results are counted, and a check with no answer is unknown, never a pass' {
        Assert-True ($out.Contains('| runs with no script error | 1 of 4 |')) $out
        Assert-True ($out.Contains('| calls a method that is missing | 1 of 4 |')) $out
        Assert-True ($out.Contains('| calls a name that does not exist | 1 of 4 |')) $out
        Assert-True ($out.Contains('| unknown: the check gave no answer | 1 of 4 |')) $out
        Assert-True ($out.Contains('1 of 4 effects had a part')) $out
    }
    Test-Case 'nothing of an effect is printed' {
        Assert-True (-not ($out -match 'secretName|draws\.html|throws\.html')) $out
    }
    Test-Case 'a folder git tracks is refused' {
        $said = ''
        try { & $batch -Dir $PSScriptRoot -Cli $fake } catch { $said = "$_" }
        Assert-True ($said.Contains('git tracks')) $said
    }
    Test-Case 'an unreadable file is counted without printing its path or name, and temp copies are removed' {
        $lockDir = Join-Path ([IO.Path]::GetTempPath()) "canvas-rgb-batch-lock-$PID"
        New-Item -ItemType Directory -Force -Path $lockDir | Out-Null
        $lockedPath = Join-Path $lockDir 'secret-locked-name.html'
        [IO.File]::WriteAllText((Join-Path $lockDir 'ok.html'), '<script>ctx.fillRect(0,0,1,1);</script>')
        [IO.File]::WriteAllText($lockedPath, '<script>ctx.drawImage(a);</script>')
        $handle = [IO.File]::Open($lockedPath, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        try {
            $lockOut = (& $batch -Dir $lockDir -Cli $fake) -join "`n"
            Assert-True ($lockOut.Contains('| could not be read | 1 of 2 |')) $lockOut
            Assert-True ($lockOut.Contains('| runs with no script error | 1 of 2 |')) $lockOut
            Assert-True (-not ($lockOut -match 'secret-locked-name|canvas-rgb-batch-lock')) $lockOut
            $leftovers = @(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Directory -Filter "canvas-rgb-batch-check-$PID*")
            Assert-True ($leftovers.Count -eq 0) "temp folders leaked: $($leftovers.Name -join ', ')"
        } finally {
            $handle.Dispose()
            Remove-Item -LiteralPath $lockDir -Recurse -Force
        }
    }
    Test-Case 'temp copies are removed when the script stops on an error, leaving other folders alone' {
        $sentinel = Join-Path ([IO.Path]::GetTempPath()) "canvas-rgb-batch-check-$PID"
        New-Item -ItemType Directory -Force -Path $sentinel | Out-Null
        $badOut = Join-Path (Join-Path $dir 'no-such-folder') 'report.md'
        try {
            $failed = $false
            try { & $batch -Dir $dir -Cli $fake -Out $badOut | Out-Null } catch { $failed = $true }
            Assert-True $failed 'expected script to stop on error'
            Assert-True (Test-Path -LiteralPath $sentinel) 'a folder this run did not create was removed'
            $leftovers = @(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Directory -Filter "canvas-rgb-batch-check-$PID-*")
            Assert-True ($leftovers.Count -eq 0) "temp folders leaked: $($leftovers.Name -join ', ')"
        } finally {
            Remove-Item -LiteralPath $sentinel -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
} finally {
    Remove-Item -LiteralPath $dir -Recurse -Force
    Remove-Item -LiteralPath $fake -Force
}

Complete-Tests -Suite 'tools/tests/EffectBatch.Tests.ps1'
