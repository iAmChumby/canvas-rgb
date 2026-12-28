$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\..\installer\tests\_assert.ps1')

# Static safety and helper tests for tools/ble-list.ps1 (#566).
# Parses the script AST to ensure it contains no write, subscribe, pair, unpair,
# Invoke-Expression, or Add-Type with outside code, and tests masking and read policy
# on made-up data. Never touches a Bluetooth device.

$scriptPath = [System.IO.Path]::Combine($PSScriptRoot, '..', 'ble-list.ps1')
$docsPath = [System.IO.Path]::Combine($PSScriptRoot, '..', '..', 'docs', 'protocols', '8bitdo-ble.md')
$privateUuid = '00010203-0405-0607-0809-0a0b0c0d1912'

function Get-BleScriptProblems {
    param([string]$Text)

    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseInput($Text, [ref]$tokens, [ref]$errors)
    $problems = New-Object System.Collections.ArrayList

    if ($errors -and $errors.Count -gt 0) {
        foreach ($e in $errors) {
            [void]$problems.Add("parse error: $($e.Message)")
        }
        return @($problems)
    }

    $forbiddenCommands = @(
        'Invoke-Expression', 'iex',
        'Invoke-Command', 'Invoke-RestMethod', 'Invoke-WebRequest', 'curl', 'wget',
        'Set-Content', 'Add-Content', 'Out-File',
        'Set-ItemProperty', 'New-ItemProperty', 'Remove-ItemProperty',
        'Start-Process'
    )
    $forbiddenInvokePattern = '(?i)^(Write.*|.*WriteAsync.*|.*WriteValue.*|.*WriteClientCharacteristic.*|Pair.*|Unpair.*|.*PairAsync.*|.*UnpairAsync.*|.*RequestPair.*|.*Subscribe.*|add_ValueChanged|remove_ValueChanged|Register.*|Unregister.*|RequestAccess.*)$'
    $forbiddenMemberPattern = '(?i)^(ValueChanged|add_ValueChanged|remove_ValueChanged|WriteValueAsync|WriteValueWithResultAsync|WriteClientCharacteristicConfigurationDescriptorAsync|WriteClientCharacteristicConfigurationDescriptorWithResultAsync|PairAsync|UnpairAsync|CustomPair|RequestPairAsync)$'

    $commands = $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.CommandAst] }, $true)
    foreach ($cmd in $commands) {
        $name = $cmd.GetCommandName()
        if (-not $name) { continue }
        if ($forbiddenCommands -contains $name) {
            [void]$problems.Add("forbidden command: $name")
        }
        if ($name -ieq 'Add-Type') {
            $ok = $false
            if ($cmd.CommandElements.Count -eq 3) {
                $flag = $cmd.CommandElements[1]
                $val = $cmd.CommandElements[2]
                if ($flag -is [System.Management.Automation.Language.CommandParameterAst] -and
                    $flag.ParameterName -ieq 'AssemblyName' -and
                    $val -is [System.Management.Automation.Language.StringConstantExpressionAst] -and
                    $val.Value -ceq 'System.Runtime.WindowsRuntime') {
                    $ok = $true
                }
            }
            if (-not $ok) {
                [void]$problems.Add("forbidden Add-Type usage: $($cmd.Extent.Text)")
            }
        }
    }

    $invokes = $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.InvokeMemberExpressionAst] }, $true)
    foreach ($inv in $invokes) {
        $member = $inv.Member.Extent.Text
        if ($member -match $forbiddenInvokePattern) {
            [void]$problems.Add("forbidden method call: $member")
        }
    }

    $members = $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.MemberExpressionAst] }, $true)
    foreach ($mem in $members) {
        $member = $mem.Member.Extent.Text
        if ($member -match $forbiddenMemberPattern) {
            [void]$problems.Add("forbidden member access: $member")
        }
    }

    return @($problems)
}

$realText = [System.IO.File]::ReadAllText($scriptPath)
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($scriptPath, [ref]$null, [ref]$parseErrors)

# Load pure helper functions from ble-list.ps1 without running Get-BleMain.
$helperNames = @(
    'Protect-BleText',
    'Get-BleUuidLabel',
    'Get-BleReadPolicy',
    'Get-RemainingMs',
    'Format-BleBytes',
    'Get-BleDescriptorSummary',
    'ConvertFrom-WinRtBuffer'
)
foreach ($fnName in $helperNames) {
    $fn = $ast.Find({
        param($n)
        $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $fnName
    }, $true)
    if (-not $fn) { throw "tools/ble-list.ps1 is missing $fnName" }
    . ([scriptblock]::Create($fn.Extent.Text))
}

Test-Case 'ble-list.ps1 parses cleanly and has no forbidden calls' {
    Assert-Equal @($parseErrors).Count 0 'unexpected parse errors'
    $problems = @(Get-BleScriptProblems -Text $realText)
    Assert-Equal $problems.Count 0 ($problems -join '; ')
}

Test-Case 'the AST check catches writes, subscribes, pairing, Invoke-Expression, and outside Add-Type' {
    $badSamples = @(
        @{ Name = 'WriteValueAsync'; Code = '$chr.WriteValueAsync($buf)' },
        @{ Name = 'WriteValueWithResultAsync'; Code = '$chr.WriteValueWithResultAsync($buf)' },
        @{ Name = 'CCCD write'; Code = '$chr.WriteClientCharacteristicConfigurationDescriptorAsync($mode)' },
        @{ Name = 'ValueChanged subscribe'; Code = '$chr.add_ValueChanged($handler)' },
        @{ Name = 'ValueChanged event'; Code = '$null = $chr.ValueChanged' },
        @{ Name = 'PairAsync'; Code = '$dev.DeviceInformation.Pairing.PairAsync()' },
        @{ Name = 'UnpairAsync'; Code = '$dev.DeviceInformation.Pairing.UnpairAsync()' },
        @{ Name = 'Invoke-Expression'; Code = 'Invoke-Expression $cmd' },
        @{ Name = 'iex alias'; Code = 'iex $cmd' },
        @{ Name = 'Add-Type C# source'; Code = 'Add-Type -TypeDefinition "public class Bad {}"' },
        @{ Name = 'Add-Type file path'; Code = 'Add-Type -Path "bad.cs"' },
        @{ Name = 'Add-Type other assembly'; Code = 'Add-Type -AssemblyName System.Net.Http' }
    )
    foreach ($s in $badSamples) {
        $found = @(Get-BleScriptProblems -Text $s.Code)
        Assert-True ($found.Count -gt 0) "expected AST check to reject: $($s.Name)"
    }
}

Test-Case 'Protect-BleText masks addresses, device id paths, and serial strings without corrupting UUIDs' {
    Assert-Equal (Protect-BleText 'AA:BB:CC:DD:EE:FF') '[address]' 'colon MAC'
    Assert-Equal (Protect-BleText 'aa-bb-cc-dd-ee-ff') '[address]' 'hyphen MAC'
    Assert-Equal (Protect-BleText 'id=BluetoothLE#BluetoothLEaa:bb:cc:dd:ee:ff-11:22:33:44:55:66') 'id=[address]' 'WinRT LE id'
    Assert-Equal (Protect-BleText '\\?\BTHLEDevice#{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&022dc8_PID&6012_aabbccddeeff\8&123&0&0010') '[address]' 'device path'
    Assert-Equal (Protect-BleText 'BTHLE\Dev_aabbccddeeff\7&1234567&0&aabbccddeeff') '[address]' 'BTHLE path'
    Assert-Equal (Protect-BleText 'Serial: SN-FAKE-12345' -SensitiveValue 'SN-FAKE-12345') 'Serial: [address]' 'explicit serial'
    Assert-Equal (Protect-BleText $privateUuid) $privateUuid 'private UUID untouched'
    Assert-Equal (Protect-BleText '00001812-0000-1000-8000-00805f9b34fb') '00001812-0000-1000-8000-00805f9b34fb' 'HID UUID untouched'
}

Test-Case 'Get-BleReadPolicy enforces no-read rules for sensitive IDs and private service' {
    $serial = Get-BleReadPolicy -ServiceUuid '0000180a-0000-1000-8000-00805f9b34fb' -CharUuid '00002a25-0000-1000-8000-00805f9b34fb' -CanRead $true -AllowPrivate $true
    Assert-True (-not $serial.ShouldRead) '0x2A25 must never be read'
    Assert-True ($serial.Reason -match '\[address\]') '0x2A25 reason mentions masking'

    $sysId = Get-BleReadPolicy -ServiceUuid '0000180a-0000-1000-8000-00805f9b34fb' -CharUuid '00002a23-0000-1000-8000-00805f9b34fb' -CanRead $true -AllowPrivate $true
    Assert-True (-not $sysId.ShouldRead) '0x2A23 must never be read'
    Assert-True ($sysId.Reason -match '\[address\]') '0x2A23 reason mentions masking'

    $privOff = Get-BleReadPolicy -ServiceUuid $privateUuid -CharUuid '00010203-0405-0607-0809-0a0b0c0d2b12' -CanRead $true -AllowPrivate $false
    Assert-True (-not $privOff.ShouldRead) 'private service skipped without -ReadPrivate'

    $privOn = Get-BleReadPolicy -ServiceUuid $privateUuid -CharUuid '00010203-0405-0607-0809-0a0b0c0d2b12' -CanRead $true -AllowPrivate $true
    Assert-True $privOn.ShouldRead 'private service readable with -ReadPrivate and Read flag'

    $noRead = Get-BleReadPolicy -ServiceUuid $privateUuid -CharUuid '00010203-0405-0607-0809-0a0b0c0d2b12' -CanRead $false -AllowPrivate $true
    Assert-True (-not $noRead.ShouldRead) 'characteristic without Read flag is never read'

    $batt = Get-BleReadPolicy -ServiceUuid '0000180f-0000-1000-8000-00805f9b34fb' -CharUuid '00002a19-0000-1000-8000-00805f9b34fb' -CanRead $true -AllowPrivate $false
    Assert-True $batt.ShouldRead 'standard readable characteristic is read'
}

Test-Case 'descriptor summaries and time budget helpers behave as expected' {
    Assert-True ((Get-BleDescriptorSummary -Uuid '00002902-0000-1000-8000-00805f9b34fb' -Bytes ([byte[]]@(0, 0))) -match '\(none\)') 'CCCD none'
    Assert-True ((Get-BleDescriptorSummary -Uuid '00002902-0000-1000-8000-00805f9b34fb' -Bytes ([byte[]]@(1, 0))) -match '\(notify\)') 'CCCD notify'
    Assert-True ((Get-BleDescriptorSummary -Uuid '00002902-0000-1000-8000-00805f9b34fb' -Bytes ([byte[]]@(2, 0))) -match '\(indicate\)') 'CCCD indicate'
    Assert-True ((Get-BleDescriptorSummary -Uuid '00002908-0000-1000-8000-00805f9b34fb' -Bytes ([byte[]]@(5, 2))) -match 'report id 0x05, output') 'report ref'
    $descMac = [System.Text.Encoding]::UTF8.GetBytes('Pad AA:BB:CC:DD:EE:FF')
    Assert-True ((Get-BleDescriptorSummary -Uuid '00002901-0000-1000-8000-00805f9b34fb' -Bytes $descMac) -match '\[address\]') 'user desc masks MAC'

    Assert-Equal (Get-RemainingMs -ElapsedMs 1000 -BudgetMs 60000 -PerOpMs 5000) 5000 'normal cap'
    Assert-Equal (Get-RemainingMs -ElapsedMs 58000 -BudgetMs 60000 -PerOpMs 5000) 2000 'clamped to total budget'
    Assert-Equal (Get-RemainingMs -ElapsedMs 60000 -BudgetMs 60000 -PerOpMs 5000) 0 'budget exhausted'
}

if ($PSVersionTable.PSEdition -ne 'Desktop') {
    Skip-Case 'a Windows buffer becomes its bytes' 'it needs Windows PowerShell 5.1, like the script'
} else {
    Test-Case 'a Windows buffer becomes its bytes' {
        # The first run on a real pad stopped here: PowerShell found no ToArray for the buffer (#566).
        Add-Type -AssemblyName System.Runtime.WindowsRuntime
        $null = [Windows.Security.Cryptography.CryptographicBuffer, Windows.Security.Cryptography, ContentType = WindowsRuntime]
        $buffer = [Windows.Security.Cryptography.CryptographicBuffer]::CreateFromByteArray([byte[]]@(0x38, 0x42, 0x69))
        Assert-Equal ((ConvertFrom-WinRtBuffer -Buffer $buffer) -join ',') '56,66,105' 'three bytes'
        $single = [Windows.Security.Cryptography.CryptographicBuffer]::CreateFromByteArray([byte[]]@(0x62))
        Assert-Equal ((ConvertFrom-WinRtBuffer -Buffer $single) -join ',') '98' 'one byte'
        Assert-Equal @(ConvertFrom-WinRtBuffer -Buffer $null).Count 0 'no buffer'
    }
}

Test-Case 'protocol doc exists, names the private service, and contains no MAC address' {
    Assert-True (Test-Path -LiteralPath $docsPath -PathType Leaf) 'docs/protocols/8bitdo-ble.md exists'
    $doc = [System.IO.File]::ReadAllText($docsPath)
    Assert-True ($doc.Contains($privateUuid)) 'doc names private service UUID'
    Assert-True ($doc -notmatch '(?i)(?<![0-9a-f-])([0-9a-f]{2}[:-]){5}[0-9a-f]{2}(?![0-9a-f-])') 'doc has no MAC address'
}

Complete-Tests -Suite 'tools/tests/BleList.Tests.ps1'
