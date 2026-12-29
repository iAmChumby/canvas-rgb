$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# Tests for tools/with-build-lock.ps1: a light check never waits for a heavy build, and a heavy build
# still waits for another. The lock under test has its own name (BUILD_LOCK_NAME) and its own log
# folder, so a real build on this machine neither delays the suite nor is delayed by it.

$script = [System.IO.Path]::Combine($PSScriptRoot, '..', 'with-build-lock.ps1')
$lockName = 'Global\canvas-rgb-lock-test-' + [guid]::NewGuid().ToString('N')
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('canvas-rgb-lock-' + [guid]::NewGuid().ToString('N'))

$ast = [System.Management.Automation.Language.Parser]::ParseFile($script, [ref]$null, [ref]$null)
$fn = $ast.Find({ param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Test-LightCommand' }, $true)
if (-not $fn) { throw 'with-build-lock.ps1 has no Test-LightCommand' }
. ([scriptblock]::Create($fn.Extent.Text))

Test-Case 'only the named light checks are light' {
    $light = @(
        'cargo +stable fmt', 'cargo fmt --all', 'cargo metadata --no-deps',
        'npm --prefix app/web run typecheck', 'npm run lint', 'npx tsc --noEmit', 'npx --prefix app/web eslint src/a.ts',
        'npm --prefix app/web test -- src/lib/__tests__/a.test.ts src/b.test.tsx', 'npm run test -- a.test.mjs', 'npx vitest run src/a.test.ts', 'npm.cmd run typecheck'
    )
    $heavy = @(
        'cargo check -p canvas-daemon',
        'cargo test -p canvas-core', 'cargo test -p canvas-daemon --test scenes', 'cargo clippy --workspace --all-targets', 'cargo build --release', 'cargo run -- check',
        'cargo --config x=1 test', 'cargo', 'npm --prefix app/web run build', 'npm --prefix app/web ci', 'npm --prefix app/web test', 'npm test -- src/views',
        'npm test -- src/views a.test.ts', 'npm run typecheck-all', 'npm --prefix lint run build', 'npx vitest run', 'npx vitest run src', 'npx vitest a.test.ts', 'npx tauri build',
        'powershell -NoProfile -File tools/build-installer.ps1', 'tsc'
    )
    foreach ($c in $light) { Assert-True (Test-LightCommand ($c -split ' ')) "expected light: $c" }
    foreach ($c in $heavy) { Assert-True (-not (Test-LightCommand ($c -split ' '))) "expected heavy: $c" }
}

if (-not (Get-Command powershell.exe -ErrorAction SilentlyContinue)) {
    Skip-Case 'the lanes on real processes' 'the lock is a Windows mutex and there is no powershell.exe'
    Complete-Tests -Suite 'tools/tests/BuildLock.Tests.ps1'
}

New-Item -ItemType Directory -Path $work | Out-Null
$oldName = $env:BUILD_LOCK_NAME
$oldLocal = $env:LOCALAPPDATA
$held = @()
$procs = @()
function Start-Locked {
    param([string]$Id, [string]$Command)
    $p = Start-Process -FilePath 'powershell.exe' -ArgumentList "-NoProfile -File `"$script`" $Command" -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $work "$Id.out") -RedirectStandardError (Join-Path $work "$Id.err")
    $null = $p.Handle  # without this, ExitCode is empty after the process ends
    $script:procs += $p
    return $p
}
function Wait-ForWaiting {
    param([string]$Id, $Process)
    # The script's own line says it is waiting; the cap only ends a wait that would hang.
    for ($i = 0; $i -lt 600; $i++) {
        if ($Process.HasExited) { throw "$Id ran instead of waiting" }
        $out = Get-Content -LiteralPath (Join-Path $work "$Id.out") -Raw -ErrorAction SilentlyContinue
        if ($out -and $out.Contains('waiting for another build')) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "$Id never said it was waiting"
}
function Lock-Name { param([string]$N) $m = New-Object System.Threading.Mutex($false, $N); if (-not $m.WaitOne(0)) { throw "could not take $N" }; $script:held += $m; return $m }
try {
    $env:BUILD_LOCK_NAME = $lockName
    $env:LOCALAPPDATA = $work
    Test-Case 'while a build holds the heavy lock, a light check runs and a second build waits' {
        $m = Lock-Name $lockName
        $second = Start-Locked 'heavy' 'cmd /c exit 7'
        # `cargo --version fmt` is classed by its subcommand and only prints the version.
        $check = Start-Locked 'light' 'cargo --version fmt'
        Assert-True ($check.WaitForExit(60000)) 'the light check finished with the heavy lock held'
        Assert-Equal $check.ExitCode 0 (Get-Content -LiteralPath (Join-Path $work 'light.err') -Raw)
        Wait-ForWaiting 'heavy' $second
        $m.ReleaseMutex()
        Assert-True ($second.WaitForExit(60000)) 'the second build ran once the lock was free'
        Assert-Equal $second.ExitCode 7 'the exit code of the command'
    }
    Test-Case 'a third light check waits for a light lane, and a build does not' {
        $a = Lock-Name "$lockName-light-1"
        $b = Lock-Name "$lockName-light-2"
        $third = Start-Locked 'third' 'cargo --version fmt'
        $build = Start-Locked 'build' 'cmd /c exit 0'
        Assert-True ($build.WaitForExit(60000)) 'the build ran with both light lanes held'
        Wait-ForWaiting 'third' $third
        $b.ReleaseMutex()
        Assert-True ($third.WaitForExit(60000)) 'the third check ran once a lane was free'
        Assert-Equal $third.ExitCode 0 'its exit code'
        $a.ReleaseMutex()
    }
    Test-Case 'the log names the lane' {
        $log = Get-Content -LiteralPath ([System.IO.Path]::Combine($work, 'agent-build-lock', 'lock.log')) -Raw
        Assert-True ($log -match 'acquired.*lane=light.*cargo --version fmt') $log
        Assert-True ($log -match 'released.*lane=heavy.*cmd /c exit 7') $log
    }
    Test-Case 'a command runs below normal priority, with four test workers' {
        $say = Join-Path $work 'say.ps1'
        Set-Content -LiteralPath $say -Value '"$((Get-Process -Id $PID).PriorityClass) $env:VITEST_MAX_WORKERS"'
        $oldWorkers = $env:VITEST_MAX_WORKERS
        $env:VITEST_MAX_WORKERS = $null
        try { $p = Start-Locked 'prio' "powershell -NoProfile -ExecutionPolicy Bypass -File `"$say`"" } finally { $env:VITEST_MAX_WORKERS = $oldWorkers }
        Assert-True ($p.WaitForExit(60000)) 'the command ended'
        Assert-Equal "$(Get-Content -LiteralPath (Join-Path $work 'prio.out') -Raw)".Trim() 'BelowNormal 4' 'priority and workers'
    }
    Test-Case 'a log another lane is writing never fails or dirties a command' {
        $log = [System.IO.Path]::Combine($work, 'agent-build-lock', 'lock.log')
        $busy = [System.IO.File]::Open($log, 'Open', 'ReadWrite', 'None')
        try {
            $p = Start-Locked 'busylog' 'cmd /c exit 5'
            Assert-True ($p.WaitForExit(60000)) 'the command ended with the log held'
        } finally { $busy.Dispose() }
        Assert-Equal $p.ExitCode 5 'the exit code of the command'
        Assert-Equal "$(Get-Content -LiteralPath (Join-Path $work 'busylog.err') -Raw)".Trim() '' 'nothing on stderr'
    }
} finally {
    $env:BUILD_LOCK_NAME = $oldName
    $env:LOCALAPPDATA = $oldLocal
    foreach ($p in $procs) { if (-not $p.HasExited) { & taskkill.exe /T /F /PID $p.Id 2>&1 | Out-Null } }
    foreach ($m in $held) { $m.Dispose() }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

Complete-Tests -Suite 'tools/tests/BuildLock.Tests.ps1'
