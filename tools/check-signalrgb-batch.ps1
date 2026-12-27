# Checks a folder of effects with `effects check` and counts which missing features come up most.
# The folder holds other people's effects, so it stays outside git and the output holds counts
# only: no file name, no message and no line of an effect.
#
#   powershell -NoProfile -File tools/check-signalrgb-batch.ps1 -Dir .build/signalrgb-batch
param(
    [Parameter(Mandatory = $true)][string]$Dir,
    # The canvas-rgb command line: canvas-rgb, or a built canvas-rgb-cli.
    [string]$Cli = 'canvas-rgb',
    [string]$Out,
    [switch]$AllowTracked
)
$ErrorActionPreference = 'Stop'

# What docs/effects.md lists as missing, with how a file asks for it.
$features = [ordered]@{
    'drawing text (fillText, strokeText, measureText)' = '\.(fillText|strokeText|measureText)\s*\('
    'text settings (font, textAlign, textBaseline)'    = '\.(font|textAlign|textBaseline)\s*=(?!=)'
    'clip'                                             = '\.clip\s*\('
    'other paths (isPointInPath, arcTo, roundRect)'    = '\.(isPointInPath|arcTo|roundRect)\s*\('
    'line settings (lineCap, lineJoin, dashes)'        = '\.(lineCap|lineJoin|miterLimit|lineDashOffset)\s*=(?!=)|\.(setLineDash|getLineDash)\s*\('
    'shadows'                                          = '\.shadow(Blur|Color|OffsetX|OffsetY)\s*=(?!=)'
    'drawImage'                                        = '\.drawImage\s*\('
    'createPattern'                                    = '\.createPattern\s*\('
    'filter'                                           = '\.filter\s*=(?!=)'
    'imageSmoothingEnabled'                            = '\.imageSmoothingEnabled\s*='
    'setInterval or clearTimeout'                      = '\b(setInterval|clearInterval|clearTimeout)\s*\('
    'document.createElement'                           = '\bdocument\s*\.\s*createElement\s*\('
    'addEventListener'                                 = '\baddEventListener\s*\('
    'document.body or window size'                     = '\bdocument\s*\.\s*body\b|\bwindow\s*\.\s*inner(Width|Height)\b'
    'localStorage'                                     = '\blocalStorage\b'
    'network (fetch, XMLHttpRequest, WebSocket)'       = '\bfetch\s*\(|\bXMLHttpRequest\b|\bWebSocket\b'
    'module scripts'                                   = '<script[^>]*\btype\s*=\s*["'']module["'']'
    'external scripts'                                 = '<script[^>]*\bsrc\s*='
    'sound (engine.audio)'                             = '\bengine\s*\.\s*audio\b'
}

# What the check said, by the words it used. The first that fits wins.
$outcomes = [ordered]@{
    'calls a name that does not exist' = 'is not defined'
    'calls a method that is missing'   = 'not a function'
    'syntax error'                     = 'SyntaxError'
    'took too long'                    = 'took too long|ran longer than'
    'no script, or a canvas too large' = '\bparse:'
    'other script error'               = 'Error:|the script reported an error'
}

if (-not (Test-Path -LiteralPath $Dir -PathType Container)) { throw "no folder at $Dir" }
if (-not $AllowTracked -and (Get-Command git -ErrorAction SilentlyContinue)) {
    # Outside a repository git says so on stderr, which is the answer wanted: nothing tracked.
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    $tracked = & git -C $Dir ls-files -- . 2>$null
    $ErrorActionPreference = $previous
    if ($tracked) { throw "$Dir holds files git tracks. Someone else's effect never goes into the repository; use a folder under .build/." }
}

$files = @(Get-ChildItem -LiteralPath $Dir -File -Recurse | Where-Object { $_.Extension -eq '.html' })
if ($files.Count -eq 0) { throw "no .html files in $Dir" }

$featureCounts = [ordered]@{}
foreach ($name in $features.Keys) { $featureCounts[$name] = 0 }
$outcomeCounts = [ordered]@{ 'runs with no script error' = 0 }
foreach ($name in $outcomes.Keys) { $outcomeCounts[$name] = 0 }
$outcomeCounts['could not be read'] = 0
$outcomeCounts['unknown: the check gave no answer'] = 0
$ignored = 0

# The check is handed a copy under a name of this script's own: the name of someone else's file
# never reaches a command line, which a .cmd in front of the program would read as commands.
$copies = Join-Path ([IO.Path]::GetTempPath()) "canvas-rgb-batch-check-$PID-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $copies | Out-Null
$number = 0

try {
    foreach ($file in $files) {
        $number++
        $copy = Join-Path $copies "$number.html"
        try {
            Copy-Item -LiteralPath $file.FullName -Destination $copy
            $source = [IO.File]::ReadAllText($copy)
        } catch {
            $outcomeCounts['could not be read']++
            continue
        }
        # A feature named only in a comment is not used.
        $code = [regex]::Replace($source, '(?s)/\*.*?\*/|<!--.*?-->', ' ')
        $code = [regex]::Replace($code, '(?m)(?<![:''"\\])//.*$', ' ')
        foreach ($name in $features.Keys) {
            if ($code -cmatch $features[$name]) { $featureCounts[$name]++ }
        }

        $previous = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        $global:LASTEXITCODE = $null
        # The command line writes UTF-8. Read as the console's own code page, a name with an accent
        # can take a quote with it and the report no longer reads.
        $encoding = [Console]::OutputEncoding
        [Console]::OutputEncoding = [Text.Encoding]::UTF8
        # The two streams are kept apart: a line on stderr can land in the middle of the report.
        $printed = @()
        $complained = @()
        & $Cli effects check $copy --json 2>&1 | ForEach-Object {
            if ($_ -is [Management.Automation.ErrorRecord]) { $complained += "$_" } else { $printed += "$_" }
        }
        $status = $LASTEXITCODE
        [Console]::OutputEncoding = $encoding
        $ErrorActionPreference = $previous

        $report = $null
        try { $report = ($printed -join "`n") | ConvertFrom-Json } catch { $report = $null }
        if ($report -and $null -ne $report.frames) {
            if (@($report.warnings).Count -gt 0) { $ignored++ }
            $errors = @($report.errors) -join "`n"
            if (-not $errors) { $outcomeCounts['runs with no script error']++; continue }
        } else {
            # A file that does not load has no report: the sentence is on stderr.
            $errors = $complained -join "`n"
        }
        $fits = $null
        if ($status -eq 1 -or ($report -and $errors)) {
            foreach ($name in $outcomes.Keys) { if ($errors -cmatch $outcomes[$name]) { $fits = $name; break } }
        }
        if ($fits) { $outcomeCounts[$fits]++ } else { $outcomeCounts['unknown: the check gave no answer']++ }
    }

    $lines = @("$($files.Count) effects checked", '', 'Features canvas-rgb does not have, by how many effects use them:', '')
    $lines += '| Feature | Effects |', '|---|---|'
    foreach ($entry in ($featureCounts.GetEnumerator() | Where-Object { $_.Value -gt 0 } | Sort-Object -Property @{ Expression = 'Value'; Descending = $true }, Name)) {
        $lines += "| $($entry.Name) | $($entry.Value) of $($files.Count) |"
    }
    $lines += '', 'What `effects check` found:', '', '| Result | Effects |', '|---|---|'
    foreach ($name in $outcomeCounts.Keys) { $lines += "| $name | $($outcomeCounts[$name]) of $($files.Count) |" }
    $lines += '', "$ignored of $($files.Count) effects had a part of the file ignored."

    $text = $lines -join "`n"
    if ($Out) { [IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out), "$text`n") }
    Write-Output $text
} finally {
    if (Test-Path -LiteralPath $copies) {
        Remove-Item -LiteralPath $copies -Recurse -Force -ErrorAction SilentlyContinue
    }
}
