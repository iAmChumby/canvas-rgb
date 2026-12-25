$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# Tests for tools/measure.ps1: the report must carry the daemon status returned by
# Get-DaemonStatus even when every process group is running with readable PrivateMemorySize64.
# All OS and HTTP queries are mocked so neither port 9430 nor real processes are touched.

$script = [System.IO.Path]::Combine($PSScriptRoot, '..', 'measure.ps1')

function Invoke-MeasureFake {
    param(
        [switch]$Paused,
        [string]$Power = 'running',
        [switch]$Json
    )
    $global:__measureMock = @{ Power = $Power; Tick = 0 }
    function Invoke-RestMethod {
        param($Uri, $Method, $TimeoutSec)
        return [pscustomobject]@{ power = $global:__measureMock.Power }
    }
    function Get-CimInstance {
        param($ClassName, $Property)
        return @()
    }
    function Get-Process {
        param($Name, $Id, $ErrorAction)
        $names = @('canvas-rgbd', 'canvas-rgb', 'canvas-rgb-svc', 'OpenRGB')
        if ($Name -and $names -contains $Name) {
            $idx = [array]::IndexOf($names, $Name)
            $global:__measureMock.Tick++
            return @([pscustomobject]@{
                Id                  = 100 + $idx
                TotalProcessorTime  = [TimeSpan]::FromMilliseconds($global:__measureMock.Tick * 0.1)
                PrivateMemorySize64 = [double](20MB)
                WorkingSet64        = [double](30MB)
            })
        }
        return @()
    }
    function Start-Sleep { param($Milliseconds, $Seconds) }

    $params = @{ Samples = 1; IntervalSeconds = 0.01 }
    if ($Paused) { $params.Paused = $true }
    if ($Json) { $params.Json = $true }
    try {
        $out = & $script @params | Out-String
        return [pscustomobject]@{ Output = $out; ExitCode = $LASTEXITCODE }
    } finally {
        Remove-Variable -Name __measureMock -Scope Global -ErrorAction SilentlyContinue
    }
}

Test-Case 'JSON report preserves daemonStatus when all four process groups are complete (normal)' {
    $res = Invoke-MeasureFake -Power 'running' -Json
    $report = $res.Output | ConvertFrom-Json
    Assert-Equal $report.daemonStatus.reachable $true "expected reachable=true, got: $($report.daemonStatus | ConvertTo-Json -Compress)"
    Assert-Equal $report.daemonStatus.power 'running' "expected power='running', got: $($report.daemonStatus | ConvertTo-Json -Compress)"
    Assert-Equal $report.daemonStatus.error $null "expected error=null, got: $($report.daemonStatus | ConvertTo-Json -Compress)"
}

Test-Case 'JSON report preserves daemonStatus when all four process groups are complete (-Paused)' {
    $res = Invoke-MeasureFake -Paused -Power 'paused' -Json
    $report = $res.Output | ConvertFrom-Json
    Assert-Equal $report.daemonStatus.reachable $true "expected reachable=true, got: $($report.daemonStatus | ConvertTo-Json -Compress)"
    Assert-Equal $report.daemonStatus.power 'paused' "expected power='paused', got: $($report.daemonStatus | ConvertTo-Json -Compress)"
    Assert-Equal $report.daemonStatus.error $null "expected error=null, got: $($report.daemonStatus | ConvertTo-Json -Compress)"
}

Test-Case 'markdown report prints daemon status power instead of unreachable' {
    $res = Invoke-MeasureFake -Paused -Power 'paused'
    Assert-True ($res.Output -match 'daemon status: power=paused') "expected 'daemon status: power=paused', got:`n$($res.Output)"
}

Complete-Tests -Suite 'tools/tests/Measure.Tests.ps1'
