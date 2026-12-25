$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# Tests for tools/bench.ps1: -Seconds must be positive, each sample takes one Win32_Process
# snapshot, and helper processes that spawn during the window count toward CPU from first sighting.
# Get-CimInstance and Start-Sleep are mocked so real processes are never inspected.

$script = [System.IO.Path]::Combine($PSScriptRoot, '..', 'bench.ps1')

function New-FakeProc {
    param(
        [int]$ProcessId,
        [int]$ParentProcessId,
        [string]$Name,
        [string]$ExecutablePath,
        [double]$CpuSeconds,
        [double]$PrivateBytes = 10MB,
        [string]$CreationDate = '2026-01-01T00:00:00Z'
    )
    $ticks = [double]($CpuSeconds * 1e7)
    return [pscustomobject]@{
        ProcessId        = $ProcessId
        ParentProcessId  = $ParentProcessId
        Name             = $Name
        ExecutablePath   = $ExecutablePath
        KernelModeTime   = 0.0
        UserModeTime     = $ticks
        PrivatePageCount = $PrivateBytes
        CreationDate     = $CreationDate
    }
}

function Invoke-BenchFake {
    param(
        [int]$Seconds = 2,
        [scriptblock]$SnapshotProvider
    )
    $global:__benchMock = @{ Calls = 0; Provider = $SnapshotProvider }
    function Get-CimInstance {
        param($ClassName)
        $global:__benchMock.Calls++
        return & $global:__benchMock.Provider $global:__benchMock.Calls
    }
    function Start-Sleep { param($Seconds) }

    $err = $null
    $out = $null
    $code = 0
    $global:LASTEXITCODE = 0
    try {
        $out = & $script -Name 'fake-app' -Names @('parent.exe') -Seconds $Seconds | Out-String
        $code = $global:LASTEXITCODE
    } catch {
        $err = $_.Exception.Message
        $code = 1
    } finally {
        $calls = $global:__benchMock.Calls
        Remove-Variable -Name __benchMock -Scope Global -ErrorAction SilentlyContinue
    }
    return [pscustomobject]@{ Output = $out; Error = $err; ExitCode = $code; Calls = $calls }
}

Test-Case '-Seconds 0 is rejected' {
    $res = Invoke-BenchFake -Seconds 0 -SnapshotProvider {
        param($n)
        @(New-FakeProc -ProcessId 10 -ParentProcessId 1 -Name 'parent.exe' -ExecutablePath 'C:\fake\parent.exe' -CpuSeconds 1.0)
    }
    Assert-True ($res.ExitCode -ne 0 -or $null -ne $res.Error) "expected non-zero exit or error for -Seconds 0, got exit=$($res.ExitCode) output: $($res.Output)"
    $msg = "$($res.Error)$($res.Output)"
    Assert-True ($msg -match 'Seconds') "expected message naming Seconds, got: $msg"
}

Test-Case 'helper spawned mid-window is counted in CPU from first sighting, with one snapshot per tick' {
    # Snapshot 1 (initial): parent at 1.0 s CPU.
    # Snapshot 2 (first tick): parent at 1.0 s, child spawned at 0.5 s CPU (first sighting baseline).
    # Snapshot 3 (final, after loop exits): parent at 1.0 s, child at 2.5 s CPU (+2.0 s delta).
    $global:__benchSnap = 0
    $res = Invoke-BenchFake -Seconds 1 -SnapshotProvider {
        param($n)
        $global:__benchSnap++
        if ($global:__benchSnap -eq 1) {
            return @(
                New-FakeProc -ProcessId 10 -ParentProcessId 1 -Name 'parent.exe' -ExecutablePath 'C:\fake\parent.exe' -CpuSeconds 1.0
            )
        }
        if ($global:__benchSnap -eq 2) {
            Microsoft.PowerShell.Utility\Start-Sleep -Milliseconds 1100
            return @(
                New-FakeProc -ProcessId 10 -ParentProcessId 1 -Name 'parent.exe' -ExecutablePath 'C:\fake\parent.exe' -CpuSeconds 1.0
                New-FakeProc -ProcessId 20 -ParentProcessId 10 -Name 'helper.exe' -ExecutablePath 'C:\fake\helper.exe' -CpuSeconds 0.5
            )
        }
        return @(
            New-FakeProc -ProcessId 10 -ParentProcessId 1 -Name 'parent.exe' -ExecutablePath 'C:\fake\parent.exe' -CpuSeconds 1.0
            New-FakeProc -ProcessId 20 -ParentProcessId 10 -Name 'helper.exe' -ExecutablePath 'C:\fake\helper.exe' -CpuSeconds 2.5
        )
    }
    Remove-Variable -Name __benchSnap -Scope Global -ErrorAction SilentlyContinue
    Assert-Equal $res.Error $null "unexpected error: $($res.Error)"
    $data = $res.Output | ConvertFrom-Json
    Assert-True ($data.cpu_pct_of_machine -gt 0) "expected child helper CPU delta (+2.0 s) to be counted, got cpu_pct_of_machine=$($data.cpu_pct_of_machine) ($($res.Output.Trim()))"
    Assert-Equal $data.processes 2 "expected 2 processes tracked in tree, got $($data.processes)"
    Assert-Equal $res.Calls 3 "expected exactly 3 Win32_Process snapshots (initial, tick, final), got $($res.Calls)"
}

Test-Case 'long-lived helper first seen mid-window is not credited with its prior lifetime' {
    # Child already has 1000 s CPU when first seen at tick 1, and only burns 0.0 s more before final.
    $global:__benchSnap = 0
    $res = Invoke-BenchFake -Seconds 1 -SnapshotProvider {
        param($n)
        $global:__benchSnap++
        if ($global:__benchSnap -eq 1) {
            return @(
                New-FakeProc -ProcessId 10 -ParentProcessId 1 -Name 'parent.exe' -ExecutablePath 'C:\fake\parent.exe' -CpuSeconds 5.0
            )
        }
        Microsoft.PowerShell.Utility\Start-Sleep -Milliseconds 1100
        return @(
            New-FakeProc -ProcessId 10 -ParentProcessId 1 -Name 'parent.exe' -ExecutablePath 'C:\fake\parent.exe' -CpuSeconds 5.0
            New-FakeProc -ProcessId 30 -ParentProcessId 10 -Name 'old-helper.exe' -ExecutablePath 'C:\fake\old-helper.exe' -CpuSeconds 1000.0
        )
    }
    Remove-Variable -Name __benchSnap -Scope Global -ErrorAction SilentlyContinue
    Assert-Equal $res.Error $null "unexpected error: $($res.Error)"
    $data = $res.Output | ConvertFrom-Json
    Assert-Equal $data.cpu_pct_of_machine 0.0 "expected 0% CPU when helper burns nothing after first sighting, got $($data.cpu_pct_of_machine)"
}

Complete-Tests -Suite 'tools/tests/Bench.Tests.ps1'
