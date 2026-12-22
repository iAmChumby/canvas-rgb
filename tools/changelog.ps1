<#
.SYNOPSIS
  Reads the changelog fragments in changelog.d/ (#694): checks them, prints them, or folds them into
  CHANGELOG.md as a release's section. changelog.d/README.md says how to write one.
.PARAMETER Check
  Fail when a fragment is misnamed or malformed, or when CHANGELOG.md has text under
  '## [Unreleased]' (it belongs in a fragment, where it cannot conflict).
.PARAMETER Print
  Write the waiting fragments to the output, grouped under their '### Added' style headings.
.PARAMETER Release
  Write the fragments as '## [X.Y.Z] - date' under '## [Unreleased]', update the compare links and
  delete the fragments. With no fragments it changes nothing and says so.
.PARAMETER Date
  The release date, YYYY-MM-DD (default today).
.PARAMETER Root
  The folder that holds CHANGELOG.md and changelog.d/ (default the repo root).
.EXAMPLE
  powershell -NoProfile -File tools/changelog.ps1 -Check
#>
param(
    [switch]$Check,
    [switch]$Print,
    [string]$Release = '',
    [string]$Date = '',
    [string]$Root = ''
)
$ErrorActionPreference = 'Stop'
if (([int][bool]$Check + [int][bool]$Print + [int]($Release -ne '')) -ne 1) { throw 'give one of -Check, -Print or -Release X.Y.Z' }
if ($Release -and $Release -notmatch '^\d+\.\d+\.\d+$') { throw "not a release version (X.Y.Z): $Release" }
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
if (-not $Date) { $Date = Get-Date -Format 'yyyy-MM-dd' }
if ($Date -notmatch '^\d{4}-\d{2}-\d{2}$') { throw "not a date (YYYY-MM-DD): $Date" }

$kinds = 'Added', 'Changed', 'Fixed', 'Removed', 'Security'
$utf8 = New-Object System.Text.UTF8Encoding($false)
$problems = @()
$items = @{}
$files = @()
$dir = Join-Path $Root 'changelog.d'
if (Test-Path -LiteralPath $dir) {
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -cne 'README.md' } | Sort-Object Name)
}
foreach ($f in $files) {
    if ($f.Name -cnotmatch '^[a-z0-9][a-z0-9-]*\.(added|changed|fixed|removed|security)\.md$') {
        $problems += "changelog.d/$($f.Name): the name is not <issue or slug>.<added|changed|fixed|removed|security>.md"
        continue
    }
    $kind = $Matches[1]
    $lines = @([System.IO.File]::ReadAllText($f.FullName).Trim() -split "`r?`n")
    if (($lines -join '').Contains([string][char]0xFFFD)) { $problems += "changelog.d/$($f.Name): the file is not UTF-8" }
    if ($lines[0] -notmatch '^- \S') { $problems += "changelog.d/$($f.Name): the first line must start with '- '" }
    foreach ($line in $lines) {
        if ($line -notmatch '^(- |  )\S') { $problems += "changelog.d/$($f.Name): '$line' is neither a '- ' item nor its two-space continuation" }
    }
    $items[$kind] = @($items[$kind] | Where-Object { $_ }) + $lines
}

$changelog = Join-Path $Root 'CHANGELOG.md'
if (-not $Print) {
    $text = [System.IO.File]::ReadAllText($changelog)
    $head = [regex]::Match($text, '(?m)^## \[Unreleased\][ \t]*\r?\n')
    if (-not $head.Success) { throw "CHANGELOG.md has no '## [Unreleased]' heading" }
    $rest = $text.Substring($head.Index + $head.Length)
    $body = [regex]::Match($rest, '(?s)^.*?(?=^## \[|^\[[^\]]+\]:|\z)', 'Multiline').Value
    if ($body.Trim()) { $problems += "CHANGELOG.md has text under '## [Unreleased]': move each line to its own file in changelog.d/ (see changelog.d/README.md)" }
}
if ($problems.Count) {
    foreach ($p in $problems) { Write-Host "fail: $p" }
    exit 1
}

$section = @(foreach ($k in $kinds) {
    if ($items[$k.ToLowerInvariant()]) { "### $k"; ''; $items[$k.ToLowerInvariant()]; '' }
})

if ($Check) { Write-Host "ok: $($files.Count) changelog fragment(s)"; exit 0 }
if ($Print) { $section -join "`n"; exit 0 }

if (-not $files.Count) { Write-Host 'changelog.d/ has no fragments: CHANGELOG.md is unchanged'; exit 0 }
if ($text -match "(?m)^## \[$([regex]::Escape($Release))\]") { throw "CHANGELOG.md already has a section for $Release" }
$nl = if ($text.Contains("`r`n")) { "`r`n" } else { "`n" }
$new = (@('', "## [$Release] - $Date", '') + $section) -join $nl
$text = $text.Substring(0, $head.Index + $head.Length) + $new + $nl + $rest.TrimStart()
# The compare links: Unreleased starts at this release, and this release at the one before it.
$link = [regex]::Match($text, '(?m)^\[Unreleased\]: (https://\S+/compare/)(v[^\s.]+\.[^\s]+?)\.\.\.(\S+?)[ \t]*(?=\r?$)')
if (-not $link.Success) { throw "CHANGELOG.md has no '[Unreleased]: https://.../compare/vX.Y.Z...' link" }
$g = $link.Groups
$links = "[Unreleased]: $($g[1].Value)v$Release...$($g[3].Value)$nl[$Release]: $($g[1].Value)$($g[2].Value)...v$Release"
$text = $text.Substring(0, $link.Index) + $links + $text.Substring($link.Index + $link.Length)
[System.IO.File]::WriteAllText($changelog, $text, $utf8)
foreach ($f in $files) { Remove-Item -LiteralPath $f.FullName }
Write-Host "folded $($files.Count) fragment(s) into CHANGELOG.md as $Release"
exit 0
