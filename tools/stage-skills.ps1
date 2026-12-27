<#
.SYNOPSIS
  Copies the skills for AI agents from their source, .agents/skills, into -Destination (#1135).
  tools/build-installer.ps1 stages them for Setup with this; whatever was there is replaced.
#>
param([Parameter(Mandatory)][string]$Destination)

$ErrorActionPreference = 'Stop'
$source = [System.IO.Path]::Combine((Split-Path -Parent $PSScriptRoot), '.agents', 'skills')
if (Test-Path -LiteralPath $Destination) { Remove-Item -LiteralPath $Destination -Recurse -Force }
New-Item -ItemType Directory -Path $Destination -Force | Out-Null
Get-ChildItem -LiteralPath $source -Force | Copy-Item -Destination $Destination -Recurse
