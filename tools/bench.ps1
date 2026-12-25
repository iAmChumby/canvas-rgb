# Measures one app's process tree: private memory (sampled every 2 s) and CPU over a window.
# Usage: powershell -NoProfile -File bench.ps1 -Name <label> -Roots <path-prefix,...> [-Names <proc,...>] [-Seconds 60]
# A process belongs to the app when its image path starts with one of -Roots, its name is in
# -Names, or any ancestor does (so WebView2 / helper children count).
param(
    [Parameter(Mandatory)] [string] $Name,
    [string[]] $Roots = @(),
    [string[]] $Names = @(),
    [int] $Seconds = 60
)
$ErrorActionPreference = 'SilentlyContinue'
if ($Seconds -le 0) { throw '-Seconds must be positive' }
$Roots = @($Roots | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$Names = @($Names | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$cores = [Environment]::ProcessorCount

function Get-TreeIds($all) {
    $member = @{}
    foreach ($p in $all) {
        $hit = $false
        foreach ($r in $Roots) { if ($p.ExecutablePath -and $p.ExecutablePath.StartsWith($r, 'OrdinalIgnoreCase')) { $hit = $true } }
        foreach ($n in $Names) { if ($p.Name -ieq $n -or $p.Name -ieq "$n.exe") { $hit = $true } }
        if ($hit) { $member[[int]$p.ProcessId] = $true }
    }
    # Pull in descendants.
    $changed = $true
    while ($changed) {
        $changed = $false
        foreach ($p in $all) {
            $id = [int]$p.ProcessId
            if (-not $member.ContainsKey($id) -and $member.ContainsKey([int]$p.ParentProcessId)) { $member[$id] = $true; $changed = $true }
        }
    }
    return $member
}

$cpuFirst = @{}
$cpuLast = @{}
$seen = @{}
function Record-Snapshot($all) {
    $member = Get-TreeIds $all
    $sum = 0.0
    foreach ($w in $all) {
        $id = [int]$w.ProcessId
        if (-not $member.ContainsKey($id)) { continue }
        $key = "$id|$($w.CreationDate)"
        $t = ([double]$w.KernelModeTime + [double]$w.UserModeTime) / 1e7
        if (-not $cpuFirst.ContainsKey($key)) { $cpuFirst[$key] = $t }
        $cpuLast[$key] = $t
        $sum += [double]$w.PrivatePageCount
        $seen[$w.Name] = 1
    }
    return [pscustomobject]@{ Count = $member.Count; PrivateBytes = $sum }
}

$init = Record-Snapshot @(Get-CimInstance Win32_Process)
if ($init.Count -eq 0) { Write-Output (@{ name = $Name; error = 'no process found' } | ConvertTo-Json -Compress); exit 1 }
$t0 = Get-Date
$samples = @()
while (((Get-Date) - $t0).TotalSeconds -lt $Seconds) {
    $snap = Record-Snapshot @(Get-CimInstance Win32_Process)
    $samples += $snap.PrivateBytes
    Start-Sleep -Seconds 2
}
$elapsed = ((Get-Date) - $t0).TotalSeconds
[void](Record-Snapshot @(Get-CimInstance Win32_Process))
$cpuDelta = 0.0
foreach ($k in $cpuLast.Keys) {
    $d = $cpuLast[$k] - $cpuFirst[$k]
    if ($d -gt 0) { $cpuDelta += $d }
}
$cpuPct = if ($elapsed -gt 0 -and $cores -gt 0) { [math]::Round(100 * $cpuDelta / ($elapsed * $cores), 2) } else { 0.0 }
$memMB = ($samples | Measure-Object -Average -Maximum)
$disk = 0; foreach ($r in $Roots) { if (Test-Path $r) { $disk += (Get-ChildItem $r -Recurse -File | Measure-Object Length -Sum).Sum } }
[ordered]@{
    name               = $Name
    processes          = $cpuLast.Count
    process_names      = ($seen.Keys | Sort-Object) -join ','
    private_mb_avg     = [math]::Round($memMB.Average / 1MB, 1)
    private_mb_max     = [math]::Round($memMB.Maximum / 1MB, 1)
    cpu_pct_of_machine = $cpuPct
    seconds            = [math]::Round($elapsed, 0)
    samples            = $samples.Count
    disk_mb            = [math]::Round($disk / 1MB, 1)
} | ConvertTo-Json -Compress
