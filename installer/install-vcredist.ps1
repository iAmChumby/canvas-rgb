<#
.SYNOPSIS
  Installs Microsoft's Visual C++ runtime when the PC lacks it (#1098). The Inno installer runs this
  before it stops or copies anything. Exit 0: the runtime is there. 3010: installed, restart the PC.
  20001: no download. 20002: the download is not signed by Microsoft. 20003: Microsoft's installer
  is still running after 15 minutes. 20004: it finished, but files are still missing. 1: something
  else failed. Any other: Microsoft's own code.
#>
param([Parameter(Mandatory = $true)][string]$OutDir, [string]$LogFile = '')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
try {
    exit (Install-VcRuntime -OutDir $OutDir -LogFile $LogFile)
} catch {
    Write-Step "VC++ RUNTIME FAILED: $($_.Exception.Message)" $LogFile
    exit 1
}
