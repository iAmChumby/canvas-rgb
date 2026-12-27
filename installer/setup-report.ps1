<#
.SYNOPSIS
  Keeps the logs of a setup that failed, and makes the report a person can post (#1099).
  -Collect (run elevated by setup): copies the logs into %ProgramData%\canvas-rgb\logs\setup and this
  script beside them, so that the person's own account can read both.
  Without it (run as the person): writes one scrubbed setup-report.txt into -OutDir (default: a
  folder on the Desktop) and prints the GitHub form's address. -Open shows the folder and the form.
  Run elevated after all, it writes beside itself instead, where only administrators can write.
  Nothing is ever sent from here.
#>
param(
    [switch]$Collect,
    [Parameter(Mandatory = $true)][string]$LogDir,
    [string]$SetupLog = '',
    [string]$MachineHome = '',
    [string]$OutDir = '',
    [string]$Version = '',
    [int]$Code = 0,
    [switch]$Open
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')

if ($Collect) {
    if (-not $MachineHome) { $MachineHome = Join-Path $env:ProgramData (Get-CanvasConst).AppName }
    # Never a bare folder create: the service refuses a home that others can write to.
    Initialize-MachineHome -Path $MachineHome
    $logs = Join-Path $MachineHome 'logs'
    $dest = Join-Path $logs 'setup'
    $tool = Join-Path $MachineHome 'setup-report'
    foreach ($d in $logs, $dest, $tool) {
        Assert-MachineHomeSafe -Path $d
        New-Item -ItemType Directory -Path $d -Force | Out-Null
    }
    Get-ChildItem -LiteralPath $dest -Filter '*.log' | Remove-Item -Force
    # Setup still holds its own log open, so the copy shares the file with its writer.
    # The sources are in the person's temp folder and the copies are readable by every account, so a
    # file that is a link, or sits in a folder that is one, is left out: it could name anything.
    function Copy-Shared([string]$From, [string]$To) {
        foreach ($p in $From, (Split-Path -Parent $From)) {
            if ((Get-PathAttributesIfThere -Path $p) -band [System.IO.FileAttributes]::ReparsePoint) { return }
        }
        $in = [System.IO.File]::Open($From, 'Open', 'Read', 'ReadWrite')
        try {
            $out = [System.IO.File]::Create($To)
            try { $in.CopyTo($out) } finally { $out.Dispose() }
        } finally { $in.Dispose() }
    }
    if ($SetupLog -and (Test-Path -LiteralPath $SetupLog -PathType Leaf)) { Copy-Shared $SetupLog (Join-Path $dest 'setup.log') }
    foreach ($f in Get-ChildItem -LiteralPath $LogDir -Filter 'canvas-rgb-*.log') { Copy-Shared $f.FullName (Join-Path $dest $f.Name) }
    foreach ($f in 'setup-report.ps1', 'lib.ps1') { Copy-Item -LiteralPath (Join-Path $PSScriptRoot $f) -Destination $tool -Force }
    exit 0
}

# Every name this PC knows for its people and itself. The log may be an administrator's, not ours.
$names = @($env:USERNAME, $env:COMPUTERNAME, [System.Net.Dns]::GetHostName())
if ($env:USERDOMAIN -ne 'WORKGROUP') { $names += $env:USERDOMAIN }
$users = Join-Path $env:SystemDrive 'Users'
$names += @(Get-ChildItem -LiteralPath $users -Directory -Force -ErrorAction SilentlyContinue |
    Where-Object { 'Public', 'Default', 'Default User', 'All Users' -notcontains $_.Name } | ForEach-Object { $_.Name })

# An elevated write follows any link the person's other programs planted on the Desktop (CWE-59), so an
# elevated run writes only into the protected folder this script was copied to (-Collect).
$raised = Test-IsAdmin
if ($raised) { $OutDir = Join-Path $PSScriptRoot 'canvas-rgb setup report' }
elseif (-not $OutDir) { $OutDir = Join-Path ([Environment]::GetFolderPath('Desktop')) 'canvas-rgb setup report' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$text = "canvas-rgb setup report`r`nversion: $Version`r`ncode: $Code`r`nWindows build: $(Get-WindowsBuild)`r`n"
foreach ($f in Get-ChildItem -LiteralPath $LogDir -Filter '*.log' | Sort-Object Name) {
    $log = [System.IO.File]::ReadAllText($f.FullName)
    # The end of a long log holds the failure. Cut at a line, so half a name is never left behind.
    if ($log.Length -gt 500000) {
        $log = $log.Substring($log.Length - 500000)
        $log = $log.Substring($log.IndexOf("`n") + 1)
    }
    $text += "`r`n===== $($f.Name) =====`r`n$log`r`n"
}
$report = Join-Path $OutDir 'setup-report.txt'
[System.IO.File]::WriteAllText($report, (ConvertTo-ScrubbedText -Text $text -Names $names), (New-Object System.Text.UTF8Encoding($false)))
# Only the version and the code go in the address: no log text.
$url = "https://github.com/iAmChumby/canvas-rgb/issues/new?template=setup_report.yml&version=$([uri]::EscapeDataString($Version))&code=$Code"
Write-Output $report
Write-Output $url
if ($Open) {
    # The report is made. A browser or shell that does not start must not read as no report: exit 3
    # for an elevated run (its folder is the protected one), 4 for the person's own.
    try {
        # A Setup started as administrator leaves this elevated, and a browser must not be. Then only the
        # desktop's shell opens things, as the signed-in person; without one, exit 3 and Setup shows the
        # address.
        if ($raised -and -not (Test-SessionShell)) { exit 3 }
        # token: this person's; an elevated explorer.exe hands the folder to the running shell.
        Start-Process -FilePath explorer.exe -ArgumentList ('"' + $OutDir + '"')
        if ($raised) {
            $link = Join-Path $OutDir 'Open the report form.url'
            [System.IO.File]::WriteAllText($link, "[InternetShortcut]`r`nURL=$url`r`n")
            # token: the shell's, the signed-in person's: it opens the shortcut in their browser.
            Start-Process -FilePath explorer.exe -ArgumentList ('"' + $link + '"')
        } else {
            # token: the signed-in person's, not elevated.
            Start-Process -FilePath $url
        }
    } catch {
        Write-Output $_.Exception.Message
        if (Test-IsAdmin) { exit 3 }
        exit 4
    }
}
exit 0
