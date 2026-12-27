<#
.SYNOPSIS
  Builds dist\canvas-rgb-setup-<version>.exe: generates the third-party notices, then a release
  build (web + cargo, through the build lock), stages the payload in dist\payload, runs Inno Setup 6.
.PARAMETER SkipBuild
  Reuse the existing web build and target\release binaries (still checks all four exes exist).
.PARAMETER TestFailures
  A test build of Setup that can be told to fail (/FAIL=...). Its file name ends in -test-failures.
.PARAMETER IsccPath
  Path to ISCC.exe. Default: the standard Inno Setup 6 folder, then PATH.
.EXAMPLE
  powershell -NoProfile -File tools/build-installer.ps1
#>
param(
    [switch]$SkipBuild,
    [switch]$TestFailures,
    [string]$IsccPath = ''
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $repo 'installer\lib.ps1')
$c = Get-CanvasConst

# Version: [workspace.package] version in the root Cargo.toml.
$cargo = Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw
if ($cargo -notmatch '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"(\d+\.\d+\.\d+[^"]*)"') { throw 'no [workspace.package] version in Cargo.toml' }
$version = $Matches[1]
Write-Host "version: $version"

if (-not $IsccPath) {
    $cands = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe")
    $IsccPath = $cands | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $IsccPath) { $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue; if ($cmd) { $IsccPath = $cmd.Source } }
}
if (-not $IsccPath -or -not (Test-Path -LiteralPath $IsccPath)) { throw 'ISCC.exe not found. Install Inno Setup 6 (choco install innosetup) or pass -IsccPath.' }

$freeGb = [math]::Round(([System.IO.DriveInfo]'C').AvailableFreeSpace / 1GB, 1)
# The free-space floor protects the dev PC; a GitHub runner has about 30 GB and is thrown away after.
if (-not $SkipBuild -and -not $env:GITHUB_ACTIONS -and $freeGb -lt $c.MinFreeGb) { throw "Only $freeGb GB free on C:, under $($c.MinFreeGb) GB." }

$lockTool = Join-Path $repo 'tools\with-build-lock.ps1'
function Invoke-Locked([string[]]$Command) {
    Write-Host "build: $($Command -join ' ')"
    # token: the developer's own, unelevated: the lock script runs the build tools and nothing else.
    & powershell.exe -NoProfile -File $lockTool @Command
    if ($LASTEXITCODE -ne 0) { throw "build failed (exit $LASTEXITCODE): $($Command -join ' ')" }
}
Push-Location $repo
try {
    if (-not $SkipBuild) {
        # Notices first: generate-credits.mjs needs both generated notice files, and
        # the web build copies credits.json into app/web/out. Every step fails the
        # installer build when it fails, so no release ships a Credits page without
        # its licence texts (#578). Generated notices stay in .build/ and are never
        # committed.
        New-Item -ItemType Directory -Force (Join-Path $repo '.build\notices') | Out-Null
        Invoke-Locked @('cargo', 'about', 'generate', '--locked', '--fail', '--workspace', '-c', 'about.toml', '--format', 'json', '-o', '.build/notices/rust-notices.json')
        Invoke-Locked @('cargo', 'about', 'generate', '--locked', '--fail', '--workspace', '-c', 'about.toml', 'about.hbs', '-o', '.build/notices/rust-notices.txt')
        Invoke-Locked @('node', 'app/web/scripts/generate-npm-notices.mjs')
        Invoke-Locked @('node', 'tools/fix-rust-notice-holders.mjs')
        Invoke-Locked @('node', 'tools/generate-credits.mjs')
        # Web next: the tray embeds app/web/out, including the credits asset.
        Invoke-Locked @('npm', '--prefix', 'app/web', 'run', 'build')
        # --locked: the release builds the versions in Cargo.lock and fails when the lock file
        # and the manifests disagree, instead of quietly moving the lock file (#167).
        Invoke-Locked @('cargo', 'build', '--locked', '--release', '-p', 'canvas-daemon', '-p', 'canvas-svc', '-p', 'canvas-rgb-tray')
    }
} finally { Pop-Location }

# Stage the payload: four exes, LICENSE, NOTICE, the installer scripts, the OpenRGB lock and the skills.
$dist = Join-Path $repo 'dist'
$payload = Join-Path $dist 'payload'
if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Recurse -Force }
New-Item -ItemType Directory -Path (Join-Path $payload 'installer') -Force | Out-Null
foreach ($exe in $c.DaemonExe, $c.TrayExe, $c.ServiceExe, $c.CliExe) {
    $src = Join-Path $repo "target\release\$exe"
    if (-not (Test-Path -LiteralPath $src)) { throw "target\release\$exe is missing; build first (do not pass -SkipBuild)." }
    Copy-Item -LiteralPath $src -Destination $payload
}
$exes = foreach ($exe in $c.DaemonExe, $c.TrayExe, $c.ServiceExe, $c.CliExe) { Join-Path $payload $exe }
$unnamed = @(Get-ProgramVersionProblems -Paths $exes -Version $version)
if ($unnamed.Count -gt 0) { throw ("programs without the name and version (#1110):`n" + ($unnamed -join "`n")) }
foreach ($f in 'LICENSE', 'NOTICE') { Copy-Item -LiteralPath (Join-Path $repo $f) -Destination $payload }
foreach ($f in 'lib.ps1', 'setup-elevated.ps1', 'setup-user.ps1', 'uninstall-elevated.ps1', 'uninstall-user.ps1', 'stop-canvas.ps1', 'restart-canvas.ps1', 'fetch-openrgb.ps1', 'install-vcredist.ps1', 'setup-report.ps1', 'log-reason.ps1', 'preflight.ps1', 'detect.ps1', 'check-install-dir.ps1', 'openrgb.lock.json') {
    Copy-Item -LiteralPath (Join-Path $repo "installer\$f") -Destination (Join-Path $payload 'installer')
}
# The skills for AI agents, straight from their source (#1135).
& (Join-Path $PSScriptRoot 'stage-skills.ps1') -Destination (Join-Path $payload 'skills')
$lock = Test-OpenRgbLock -Path (Join-Path $payload 'installer\openrgb.lock.json')
if (-not $lock.Ok) { throw $lock.Message }
Write-Host "payload: $payload"

# Setup installs a fixed list of Visual C++ runtime files. Read what our programs and the pinned
# OpenRGB import, so the list cannot go stale (#1098).
$check = Join-Path $dist 'openrgb-check'
if (Test-Path -LiteralPath $check) { Remove-Item -LiteralPath $check -Recurse -Force }
$orgb = Join-Path $check 'tree'
Expand-Archive -LiteralPath (Get-VerifiedOpenRgbZip -Lock $lock -OutDir $check) -DestinationPath $orgb
$gaps = @(Get-VcRuntimeGaps -Paths $payload, $orgb)
if ($gaps.Count -gt 0) { throw ("runtime files Setup does not install (`$script:VcRuntimeDlls in installer\lib.ps1):`n" + ($gaps -join "`n")) }
Remove-Item -LiteralPath $check -Recurse -Force

$iss = Join-Path $repo 'installer\inno\canvas-rgb.iss'
Write-Host "iscc: $IsccPath"
$defines = @("/DAppVersion=$version", "/DPayloadDir=$payload", "/DOutDir=$dist")
$suffix = ''
# A test build only (#1100): Setup takes /FAIL=prepare|copy|elevated|user. Never released.
if ($TestFailures) { $defines += '/DTestFailures'; $suffix = '-test-failures' }
& $IsccPath @defines $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed (exit $LASTEXITCODE)" }

$out = Join-Path $dist "canvas-rgb-setup-$version$suffix.exe"
if (-not (Test-Path -LiteralPath $out)) { throw "ISCC did not produce $out" }
$size = (Get-Item -LiteralPath $out).Length
Write-Host ''
Write-Host "installer: $out"
Write-Host ("size     : {0:N0} bytes ({1:N1} MB)" -f $size, ($size / 1MB))
Write-Host "sha256   : $(Get-FileSha256Hex -Path $out)"
exit 0
