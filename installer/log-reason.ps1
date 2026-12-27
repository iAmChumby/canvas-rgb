# Writes to -OutFile the few lines of a setup log that say why it failed (#1099). Setup shows them.
param([Parameter(Mandatory = $true)][string]$LogFile, [Parameter(Mandatory = $true)][string]$OutFile)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
[System.IO.File]::WriteAllText($OutFile, (Get-LogReason -Path $LogFile), (New-Object System.Text.UTF8Encoding($false)))
exit 0
