# Writes what the virtual PC holds into C:\vmtest\out and prints the facts as JSON.
param([Parameter(Mandatory)][string]$Since)
$ErrorActionPreference = 'Continue'
$out = 'C:\vmtest\out'
Remove-Item $out -Recurse -Force -EA 0
New-Item -ItemType Directory $out, "$out\logs" | Out-Null
$app = 'C:\Program Files\canvas-rgb'
$data = 'C:\ProgramData\canvas-rgb'
$roaming = "$env:APPDATA\canvas-rgb"
$local = @(Get-ChildItem $env:LOCALAPPDATA -Directory -Filter '*canvas*' -EA 0 | ForEach-Object FullName)
function Get-Tree($root) {
    if (-not (Test-Path $root)) { return "$root does not exist" }
    Get-ChildItem $root -Recurse -Force -EA 0 | ForEach-Object { '{0,10} {1}' -f $(if ($_.PSIsContainer) { '<dir>' } else { $_.Length }), $_.FullName }
}
$services = @(Get-CimInstance Win32_Service | Where-Object Name -match 'canvas|pawnio')
$services | ForEach-Object { "$($_.Name) state=$($_.State) start=$($_.StartMode) path=$($_.PathName)" } | Set-Content "$out\services.txt"
$processes = @(Get-Process -EA 0 | Where-Object Name -match '^(canvas|OpenRGB)')
$processes | ForEach-Object { "$($_.Name) $($_.Id) $($_.Path)" } | Set-Content "$out\processes.txt"
Get-Tree $app | Set-Content "$out\install-folder.txt"
Get-Tree $data | Set-Content "$out\programdata.txt"
@(Get-Tree $roaming) + @($local | ForEach-Object { Get-Tree $_ }) | Set-Content "$out\userdata.txt"
$i = 0
foreach ($root in @($data, $roaming) + $local) {
    # Logs and the update report only: never the API token or a settings file.
    Get-ChildItem $root -Recurse -File -Force -EA 0 | Where-Object { $_.Name -match '\.(log|jsonl)$|^update-result\.json$' -and $_.Length -lt 5MB } |
        ForEach-Object { $i++; Copy-Item $_.FullName "$out\logs\$i-$($_.Name)" -EA 0 }
}
Copy-Item C:\vmtest\*.log "$out\logs" -EA 0
# Setup's and the uninstaller's own logs, which live in a temporary folder while one of them runs.
Get-ChildItem $env:TEMP -Recurse -File -Filter 'canvas-rgb-*.log' -EA 0 | ForEach-Object { $i++; Copy-Item $_.FullName "$out\logs\$i-$($_.Name)" -EA 0 }
$events = @(Get-WinEvent -FilterHashtable @{ LogName = 'System', 'Application'; StartTime = [datetime]$Since; Level = 1, 2 } -EA 0)
$line = { "$($_.TimeCreated.ToString('HH:mm:ss')) [$($_.LogName)] $($_.ProviderName) id=$($_.Id): $($_.Message -replace '\s+', ' ')" }
$events | ForEach-Object $line | Set-Content "$out\events-all.txt"
$ours = @($events | Where-Object { $_.Message -match 'canvas|OpenRGB' } | ForEach-Object $line)
$ours | Set-Content "$out\events.txt"
$status = ''; $statusExit = $null
if (Test-Path "$app\canvas-rgb-cli.exe") {
    $status = (& "$app\canvas-rgb-cli.exe" status 2>&1 | Out-String); $statusExit = $LASTEXITCODE
}
"exit=$statusExit`r`n$status" | Set-Content "$out\status.txt"
$run = (Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -EA 0).PSObject.Properties | Where-Object { "$($_.Name) $($_.Value)" -match 'canvas' } | ForEach-Object { "$($_.Name)=$($_.Value)" }
$entries = Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*, HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\* -EA 0 |
    Where-Object DisplayName -match 'canvas-rgb' | ForEach-Object DisplayName
$paths = "$([Environment]::GetEnvironmentVariable('Path','Machine'));$([Environment]::GetEnvironmentVariable('Path','User'))" -split ';' | Where-Object { $_ -match 'canvas' }
$runtime = @{}
foreach ($f in 'vcruntime140', 'vcruntime140_1', 'msvcp140', 'msvcp140_1', 'msvcp140_2', 'msvcp140_codecvt_ids') { $runtime["$f.dll"] = Test-Path "C:\Windows\System32\$f.dll" }
$config = @{}
Get-ChildItem $data, $roaming -File -EA 0 | Where-Object Extension -in '.toml', '.json' | Where-Object Name -notmatch 'token|update|window' |
    ForEach-Object { $config[$_.Name] = (Get-FileHash $_.FullName).Hash }
# Our own programs and libraries: not OpenRGB's, not the uninstaller Inno writes.
$binaries = @(Get-ChildItem $app -Recurse -File -Include *.exe, *.dll -EA 0 | Where-Object { $_.FullName -notmatch '\\openrgb\\' -and $_.Name -notmatch '^unins' } |
    ForEach-Object { @{ file = $_.Name; product = $_.VersionInfo.ProductName; version = $_.VersionInfo.ProductVersion; sha256 = (Get-FileHash $_.FullName).Hash } })
@{
    binaries = $binaries
    services = @($services | ForEach-Object { @{ name = $_.Name; state = $_.State } })
    processes = @($processes | ForEach-Object Name | Sort-Object -Unique)
    install_folder = (Test-Path $app); programdata = (Test-Path $data); userdata = @(@($roaming) + $local | Where-Object { Test-Path $_ })
    programdata_files = @(Get-ChildItem $data -Recurse -File -Force -EA 0 | ForEach-Object { $_.FullName.Substring($data.Length + 1) })
    program_files = @(Get-ChildItem $app -Recurse -File -Force -EA 0 | ForEach-Object { $_.FullName.Substring($app.Length + 1) })
    run_keys = @($run); uninstall_entries = @($entries); path_entries = @($paths); runtime = $runtime; config = $config
    status = $status; status_exit = $statusExit; events = $ours
} | ConvertTo-Json -Depth 5 -Compress
