$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\lib.ps1')
. (Join-Path $PSScriptRoot '_assert.ps1')

# The service path handed to sc.exe must reach it as ONE argument with its quotes still on, so Windows stores the
# path quoted. Windows PowerShell 5.1's call operator does neither for a path with a space, so setup starts sc.exe
# through Invoke-NativeProgram. Proved here with a stand-in program that prints the arguments it was given.

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("canvas-rgb-svcquote-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
$dumpExe = Join-Path $tmp 'dump.exe'

try {
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    if (-not (Test-Path -LiteralPath $csc)) { Skip-Case 'stand-in program probes' 'no csc.exe under Framework64\v4.0.30319 on this machine' }
    else {
        $src = Join-Path $tmp 'dump.cs'
        [System.IO.File]::WriteAllText($src, 'class P { static int Main(string[] a) { foreach (string s in a) System.Console.WriteLine("<" + s + ">"); return a.Length; } }')
        & $csc '/nologo' "/out:$dumpExe" $src | Out-Null
        if (-not (Test-Path -LiteralPath $dumpExe)) { throw 'csc.exe did not produce the stand-in program' }

        foreach ($path in 'C:\Program Files\canvas-rgb\canvas-rgb-svc.exe', 'C:\canvas\canvas-rgb-svc.exe', "D:\my apps & 'more'\canvas rgb\canvas-rgb-svc.exe") {
            Test-Case "sc create and sc config get the quoted path as one argument: $path" {
                foreach ($a in (Get-ServiceCreateArgs -ServiceExePath $path), (Get-ServiceConfigArgs -ServiceExePath $path)) {
                    $r = Invoke-NativeProgram -FilePath $dumpExe -ArgumentList $a
                    Assert-Equal $r.ExitCode $a.Count 'the program''s own exit code comes back'
                    Assert-Equal ($r.Lines -join "`n") (@($a | ForEach-Object { "<$_>" }) -join "`n")
                    Assert-Equal $r.Lines[3] ('<"' + $path + '">')
                }
            }
        }
        Test-Case 'every argument arrives as it was given: empty, quotes, backslashes before a quote and at the end' {
            $a = @('', 'plain', 'two words', 'say "hi"', 'C:\end\', 'C:\sp ace\', 'back\"slash')
            Assert-Equal ((Invoke-NativeProgram -FilePath $dumpExe -ArgumentList $a).Lines -join "`n") (@($a | ForEach-Object { "<$_>" }) -join "`n")
        }
    }
    Test-Case 'setup-elevated.ps1 starts sc.exe only this way' {
        $t = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\setup-elevated.ps1'))
        Assert-True ($t.Contains('Get-ServiceCreateArgs -ServiceExePath $svcExe')) 'create uses Get-ServiceCreateArgs'
        Assert-True ($t.Contains('Get-ServiceConfigArgs -ServiceExePath $svcExe')) 'config uses Get-ServiceConfigArgs'
        Assert-Equal ([regex]::Matches($t, 'Invoke-NativeProgram -FilePath \$sc ')).Count 4
        Assert-True (-not $t.Contains('& $sc')) 'no call operator on sc.exe'
    }
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Complete-Tests 'ServicePathQuoting'
