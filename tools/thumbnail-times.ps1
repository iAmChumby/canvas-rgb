<#
.SYNOPSIS
  Times every effect's thumbnail through a fakes daemon and the command line: a cold start (no
  tile kept anywhere), the same daemon again, and after a restart. No device is touched.

  Needs a debug build, optimised so the render times mean something:
  cargo --config profile.dev.opt-level=3 build -p canvas-daemon --bins

.EXAMPLE
  powershell -NoProfile -File tools/thumbnail-times.ps1 -Bin $env:CARGO_TARGET_DIR\debug
#>
param([string]$Bin = 'target\debug', [int]$Port = 19716)

$ErrorActionPreference = 'Stop'
$cli = Join-Path $Bin 'canvas-rgb.exe'
if (-not (Test-Path $cli)) { $cli = Join-Path $Bin 'canvas-rgb-cli.exe' }
$work = Join-Path ([IO.Path]::GetTempPath()) "canvas-rgb-thumbnail-times-$PID"
$env:CANVAS_RGB_HOME = Join-Path $work 'home'
$env:CANVAS_RGB_TEST_API_PORT = "$Port"
$env:CANVAS_RGB_FAKE_OPENRGB_PORT = "$($Port + 1)"
$env:RUST_LOG = 'canvas_daemon=debug,canvas_rgbd=info'
New-Item -ItemType Directory -Force $env:CANVAS_RGB_HOME | Out-Null

function Start-Daemon {
    $p = Start-Process (Join-Path $Bin 'canvas-rgbd.exe') -ArgumentList '--fakes' -PassThru -WindowStyle Hidden
    for ($i = 0; $i -lt 100; $i++) {
        cmd /c "`"$cli`" about >nul 2>nul"
        if ($LASTEXITCODE -eq 0) { return $p }
        Start-Sleep -Milliseconds 100
    }
    $p | Stop-Process -Force
    throw 'the fakes daemon did not answer'
}

# Milliseconds for one tile, asked for the way a script asks.
function Get-TileMs([string]$id, [int]$n) {
    $out = Join-Path $work "tile-$n.gif"
    $clock = [Diagnostics.Stopwatch]::StartNew()
    cmd /c "`"$cli`" effects thumbnail $id --out `"$out`" >nul 2>nul"
    $ms = [int]$clock.ElapsedMilliseconds
    if ($LASTEXITCODE -ne 0) { throw "no tile for $id" }
    Remove-Item -LiteralPath $out
    return $ms
}

$daemon = $null
try {
    $daemon = Start-Daemon
    $ids = @((& $cli effects list --json | Out-String | ConvertFrom-Json).effects | ForEach-Object { if ($_.id) { $_.id } else { $_.schema.id } } | Where-Object { $_ -notlike 'pattern:*' })
    $n = 0
    $rows = foreach ($id in $ids) { $n++; [pscustomobject]@{ tile = $id; cold = (Get-TileMs $id $n); warm = (Get-TileMs $id ($n + 1000)); restart = 0 } }
    $daemon | Stop-Process -Force; $daemon.WaitForExit()
    $daemon = Start-Daemon
    foreach ($row in $rows) { $n++; $row.restart = Get-TileMs $row.tile $n }
    $rows | Sort-Object cold -Descending | Format-Table -AutoSize | Out-String
    '{0} tiles. Sum of ms: cold {1}, warm {2}, restart {3}' -f $rows.Count,
        ($rows | Measure-Object cold -Sum).Sum, ($rows | Measure-Object warm -Sum).Sum, ($rows | Measure-Object restart -Sum).Sum
} finally {
    if ($daemon -and -not $daemon.HasExited) { $daemon | Stop-Process -Force; $daemon.WaitForExit() }
    Remove-Item -LiteralPath $work -Recurse -Force
}
