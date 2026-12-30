<#
.SYNOPSIS
  Runs one build command (cargo, npm, tauri) so that agents working side by side leave the PC usable.
  Full builds and test runs hold a machine-wide mutex, one at a time (or two when
  %LOCALAPPDATA%\agent-build-lock\slots.txt says 2). Light checks never wait for them: they have two
  lanes of their own.

  Light: cargo fmt and metadata; the editor's typecheck and lint; tsc and eslint; and vitest on
  named test files. Everything else is heavy, so a command this script does not know waits its turn.

.EXAMPLE
  powershell -NoProfile -File tools/with-build-lock.ps1 cargo test -p canvas-core
  powershell -NoProfile -File tools/with-build-lock.ps1 npm --prefix app/web run typecheck

  Never pass -j / --jobs, and never set CARGO_BUILD_JOBS or RUSTC_WRAPPER: the machine's
  sccache wrapper, its job cap and Below Normal priority stay in force (~/.cargo/config.toml).
#>
# Deliberately no param() block: an advanced script would swallow cargo's `-p` as
# PowerShell's -PipelineVariable. Every argument passes through in $args untouched.

$ErrorActionPreference = 'Stop'
$Command = @($args)
if ($Command.Length -eq 0) {
    Write-Error 'with-build-lock: usage: with-build-lock.ps1 <command> [args...]'
    exit 2
}

foreach ($a in $Command) {
    if ("$a" -match '^(-j\d*|--jobs(=.*)?)$') {
        Write-Error "with-build-lock: '$a' is not allowed; the machine caps jobs (~/.cargo/config.toml)."
        exit 2
    }
}
if ($env:CARGO_BUILD_JOBS) {
    Write-Error 'with-build-lock: CARGO_BUILD_JOBS is set; unset it.'
    exit 2
}

# The person at the PC comes first: the command and everything it starts inherit Below Normal, and
# the editor's tests use four workers unless the caller asked for another number.
try { (Get-Process -Id $PID).PriorityClass = 'BelowNormal' } catch { }
if (-not $env:VITEST_MAX_WORKERS) { $env:VITEST_MAX_WORKERS = '4' }

# Is this a light check? An allow-list: anything unknown is heavy. Never let a command in that compiles
# (cargo check does: build scripts and proc macros) or runs a whole suite.
function Test-LightCommand([string[]]$c) {
    $exe = [System.IO.Path]::GetFileNameWithoutExtension($c[0])
    $rest = @($c | Select-Object -Skip 1)
    if ($exe -eq 'cargo') {
        $sub = @($rest | Where-Object { $_ -notmatch '^[-+]' })
        return ($sub.Count -gt 0 -and $sub[0] -cin 'fmt', 'metadata')
    }
    if ($exe -notin 'npm', 'npx') { return $false }
    # Drop the options that may stand before the command: --prefix takes a value.
    $words = @()
    for ($i = 0; $i -lt $rest.Count; $i++) {
        if ($rest[$i] -eq '--prefix') { $i++; continue }
        if ($rest[$i] -like '-*') { continue }
        $words += $rest[$i]
    }
    if (-not $words.Count) { return $false }
    # Named test files only: a folder, a bare filter or no filter can be the whole suite.
    $files = @($words | Where-Object { $_ -match '\.test\.(ts|tsx|mjs|js)$' })
    if ($exe -eq 'npm') {
        if ($words[0] -ceq 'run' -and $words.Count -gt 1) { $words = @($words | Select-Object -Skip 1) }
        if ($words[0] -cin 'typecheck', 'lint') { return $true }
        return ($words[0] -ceq 'test' -and $files.Count -gt 0 -and $files.Count -eq $words.Count - 1)
    }
    if ($words[0] -cin 'tsc', 'eslint') { return $true }
    return ($words[0] -ceq 'vitest' -and $words.Count -gt 2 -and $words[1] -ceq 'run' -and $files.Count -eq $words.Count - 2)
}
$light = Test-LightCommand $Command

# Global\ so agents in different sessions share it. Same name across every project on the machine.
# Slot 1 is the original lock, so an older copy of this script still waits on it. When
# %LOCALAPPDATA%\agent-build-lock\slots.txt says 2, this copy may also take slot 2 (two builds at
# once, for when nobody is at the PC). Each wait and hold is logged to lock.log beside it.
$lockName = 'Global\agent-heavy-build'
if ($env:BUILD_LOCK_NAME) { $lockName = $env:BUILD_LOCK_NAME }  # tests only
$lockDir = Join-Path $env:LOCALAPPDATA 'agent-build-lock'
$slots = 1
try {
    $slotFile = Join-Path $lockDir 'slots.txt'
    if (Test-Path $slotFile) { $n = [int]((Get-Content $slotFile -TotalCount 1).Trim()); if ($n -ge 2) { $slots = 2 } }
} catch { $slots = 1 }
$names = @($lockName)
if ($slots -ge 2) { $names += "$lockName-2" }
# Light checks: two at a time, apart from the heavy lock.
if ($light) { $names = @("$lockName-light-1", "$lockName-light-2"); $slots = 2 }
$lane = if ($light) { 'light' } else { 'heavy' }
$mutexes = @($names | ForEach-Object { New-Object System.Threading.Mutex($false, $_) })
$heldIndex = -1
$waitStart = Get-Date
function Write-LockLog([string]$event, [string]$detail) {
    try {
        if (-not (Test-Path $lockDir)) { New-Item -ItemType Directory -Force $lockDir | Out-Null }
        $line = "{0:o}`t{1}`tpid={2}`t{3}`t{4}`t{5}" -f (Get-Date), $event, $PID, $detail, (Get-Location).Path, ($Command -join ' ')
        # Two lanes can write at the same moment: wait for the other one, for a second at most. The log
        # never costs a build its result or prints an error of its own.
        for ($try = 0; $try -lt 40; $try++) {
            try { Add-Content -Path (Join-Path $lockDir 'lock.log') -Value $line -Encoding utf8 -ErrorAction Stop; break }
            catch { Start-Sleep -Milliseconds 25 }
        }
    } catch { }
}
function Wait-AnySlot([int]$ms) {
    try {
        $i = [System.Threading.WaitHandle]::WaitAny([System.Threading.WaitHandle[]]$mutexes, $ms)
        if ($i -eq [System.Threading.WaitHandle]::WaitTimeout) { return -1 }
        return $i
    } catch [System.Threading.AbandonedMutexException] {
        return $_.Exception.MutexIndex
    }
}
$held = $false
try {
    $heldIndex = Wait-AnySlot 5000
    if ($heldIndex -lt 0) {
        Write-Host "with-build-lock: waiting for another build to finish..."
        $heldIndex = Wait-AnySlot (60 * 60 * 1000)
        if ($heldIndex -lt 0) {
            Write-LockLog 'gave-up' 'waited=3600s'
            Write-Error 'with-build-lock: waited 60 minutes for the build lock; giving up.'
            exit 3
        }
    }
    $held = $true
    $waited = [int]((Get-Date) - $waitStart).TotalSeconds
    if ($waited -gt 5) { Write-Host "with-build-lock: acquired after ${waited}s" }
    Write-LockLog 'acquired' ("slot={0}`tslots={1}`twaited={2}s`tlane={3}" -f ($heldIndex + 1), $slots, $waited, $lane)
    $holdStart = Get-Date

    $exe = $Command[0]
    $rest = @()
    if ($Command.Length -gt 1) { $rest = $Command[1..($Command.Length - 1)] }
    # A command may hold the lock for at most this long; then its own process tree is ended
    # so one runaway (e.g. a debug benchmark) cannot stall every other agent's build.
    $limitSeconds = 20 * 60
    if ($env:BUILD_LOCK_LIMIT_SECONDS) { $limitSeconds = [int]$env:BUILD_LOCK_LIMIT_SECONDS }
    $ErrorActionPreference = 'Continue'
    $job = Start-Job -ScriptBlock {
        param($e, $r, $dir)
        Set-Location $dir
        & $e @r 2>&1 | ForEach-Object { "$_" }
        "__EXIT__$LASTEXITCODE"
    } -ArgumentList $exe, $rest, (Get-Location).Path
    $deadline = (Get-Date).AddSeconds($limitSeconds)
    $code = 1
    while ($true) {
        foreach ($line in (Receive-Job $job -ErrorAction SilentlyContinue)) {
            if ("$line" -match '^__EXIT__(-?\d+)$') { $code = [int]$Matches[1] } else { Write-Host $line }
        }
        if ($job.State -ne 'Running') { break }
        if ((Get-Date) -gt $deadline) {
            Write-Host "with-build-lock: TIMEOUT after $limitSeconds s; ending '$($Command -join ' ')'"
            # Start-Job runs in a child powershell.exe of this process; end that tree only.
            $kids = Get-CimInstance Win32_Process -Filter "ParentProcessId = $PID" | Where-Object { $_.Name -eq 'powershell.exe' }
            foreach ($k in $kids) { & taskkill.exe /T /F /PID $k.ProcessId 2>&1 | Out-Null }
            Stop-Job $job -ErrorAction SilentlyContinue
            $code = 124
            break
        }
        Start-Sleep -Milliseconds 250
    }
    foreach ($line in (Receive-Job $job -ErrorAction SilentlyContinue)) {
        if ("$line" -match '^__EXIT__(-?\d+)$') { $code = [int]$Matches[1] } else { Write-Host $line }
    }
    Remove-Job $job -Force
} finally {
    if ($held) {
        Write-LockLog 'released' ("slot={0}`theld={1}s`texit={2}`tlane={3}" -f ($heldIndex + 1), [int]((Get-Date) - $holdStart).TotalSeconds, $code, $lane)
        $mutexes[$heldIndex].ReleaseMutex()
    }
    foreach ($m in $mutexes) { $m.Dispose() }
}
exit $code
