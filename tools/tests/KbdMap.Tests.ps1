$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# tools/kbd-map.py pauses canvas-rgb and puts its output back as it found it (#947). The check
# replaces everything that would open the keyboard or start a process.

if (-not (Get-Command python -ErrorAction SilentlyContinue)) {
    Skip-Case 'kbd-map leaves the output as it found it' 'there is no python'
    Complete-Tests -Suite 'tools/tests/KbdMap.Tests.ps1'
}

Test-Case 'kbd-map leaves the output as it found it' {
    $out = & python -I (Join-Path $PSScriptRoot 'kbd_map_output.py') | Out-String
    Assert-Equal $LASTEXITCODE 0 $out
}

Complete-Tests -Suite 'tools/tests/KbdMap.Tests.ps1'
