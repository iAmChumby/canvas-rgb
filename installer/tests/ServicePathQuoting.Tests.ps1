$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# The service path handed to sc.exe must reach it with its quotes still on, so the service
# control manager stores the path quoted. Windows PowerShell 5.1 passes an argument like
# '"C:\Program Files\svc.exe"' to a native program without escaping the embedded quotes, so
# the child's argv parser (CommandLineToArgvW) strips them and sc.exe stores the path
# unquoted. The quotes have to arrive backslash-escaped (\") so one argv element carries
# the literal quote characters. Proved here with a stand-in program that writes its raw
# command line (Environment.CommandLine), under Windows PowerShell 5.1.

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("canvas-rgb-svcquote-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
$dumpExe = Join-Path $tmp 'dump.exe'
$dumpOut = Join-Path $tmp 'cmdline.txt'

function Invoke-DumpExe([string[]]$PrefixArgs) {
    $env:CANVAS_RGB_DUMP_OUT = $dumpOut
    if (Test-Path -LiteralPath $dumpOut) { Remove-Item -LiteralPath $dumpOut -Force }
    & $dumpExe @PrefixArgs | Out-Null
    if (-not (Test-Path -LiteralPath $dumpOut)) { throw 'the stand-in program did not run' }
    return [System.IO.File]::ReadAllText($dumpOut)
}

try {
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    if (-not (Test-Path -LiteralPath $csc)) { Skip-Case 'stand-in program probes' 'no csc.exe under Framework64\v4.0.30319 on this machine' }
    else {
        $src = Join-Path $tmp 'dump.cs'
        [System.IO.File]::WriteAllText($src, @'
using System; using System.IO;
class P { static int Main(string[] a) { File.WriteAllText(Environment.GetEnvironmentVariable("CANVAS_RGB_DUMP_OUT"), Environment.CommandLine); return 0; } }
'@)
        & $csc '/nologo' "/out:$dumpExe" $src | Out-Null
        if (-not (Test-Path -LiteralPath $dumpExe)) { throw 'csc.exe did not produce the stand-in program' }

        $spaced = 'C:\Program Files\canvas-rgb\canvas-rgb-svc.exe'
        $plain = 'C:\canvas\canvas-rgb-svc.exe'

        Test-Case 'sc create: the quoted path arrives backslash-escaped at a child process (path with a space), under Windows PowerShell 5.1' {
            if ($PSVersionTable.PSVersion.Major -ne 5) { Skip-Case 'sc create quoting probe' "this proof is for Windows PowerShell 5.1, this host is $($PSVersionTable.PSVersion)" }
            $a = Get-ServiceCreateArgs -ServiceExePath $spaced
            $raw = Invoke-DumpExe $a
            Assert-True ($raw.Contains('binPath= \"' + $spaced + '\"')) "raw command line was: $raw"
        }
        Test-Case 'sc create: the quoted path arrives backslash-escaped at a child process (path without a space)' {
            $a = Get-ServiceCreateArgs -ServiceExePath $plain
            $raw = Invoke-DumpExe $a
            Assert-True ($raw.Contains('binPath= \"' + $plain + '\"')) "raw command line was: $raw"
        }
        Test-Case 'sc config: the quoted path arrives backslash-escaped too, so an update repairs an unquoted registration' {
            Assert-True ($null -ne (Get-Command Get-ServiceConfigArgs -ErrorAction SilentlyContinue)) 'lib.ps1 has Get-ServiceConfigArgs'
            $raw = Invoke-DumpExe (Get-ServiceConfigArgs -ServiceExePath $spaced)
            Assert-True ($raw.Contains('binPath= \"' + $spaced + '\"')) "raw command line was: $raw"
            Assert-True ($raw.Contains('config')) "raw command line was: $raw"
        }
        Test-Case 'setup-elevated.ps1 registers through the same builders for create and for config' {
            $t = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-elevated.ps1'))
            Assert-True ($t.Contains('Get-ServiceCreateArgs -ServiceExePath $svcExe')) 'create uses Get-ServiceCreateArgs'
            Assert-True ($t.Contains('Get-ServiceConfigArgs -ServiceExePath $svcExe')) 'config uses Get-ServiceConfigArgs'
            Assert-True ($t -notmatch [regex]::Escape("& `$sc config")) 'no inline sc config with its own quoting remains'
        }
    }
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Complete-Tests 'ServicePathQuoting'
