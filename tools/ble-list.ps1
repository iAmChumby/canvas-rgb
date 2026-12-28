<#
.SYNOPSIS
Read-only WinRT GATT listing for one paired Bluetooth LE device.

.DESCRIPTION
Lists the GATT services, characteristics, properties, and descriptors of one paired Bluetooth LE
device picked by name. Reads characteristic values only when the characteristic advertises the
Read property. Never writes, never subscribes to notifications or indications, never pairs,
unpairs, or changes any device or system setting.

The private service 00010203-0405-0607-0809-0a0b0c0d1912 may be firmware update; its
characteristics are listed, and their values are not read unless -ReadPrivate is passed.
Serial Number String (0x2A25) and System ID (0x2A23) are named and never read.
Bluetooth addresses, device ID paths, and serial strings are masked as [address].

Runs under Windows PowerShell 5.1. Each read runs once with a timeout and no retries, and the
script ends within 60 seconds.

Exit codes:
  0  Device found and listed.
  2  Device not paired, not found, asleep, turned off, or unreachable.
  1  Other error.
#>
param(
    [string]$DeviceName = '8BitDo Ultimate 2 Wireless',
    [switch]$ReadPrivate,
    [ValidateRange(1, 15)]
    [int]$TimeoutSeconds = 5,
    [ValidateRange(1, 60)]
    [int]$TotalTimeoutSeconds = 60
)

$ErrorActionPreference = 'Stop'

$script:PrivateServiceUuid = '00010203-0405-0607-0809-0a0b0c0d1912'
$script:SerialNumberCharUuid = '00002a25-0000-1000-8000-00805f9b34fb'
$script:SystemIdCharUuid = '00002a23-0000-1000-8000-00805f9b34fb'

function Protect-BleText {
    param(
        [AllowEmptyString()]
        [string]$Text,
        [string]$SensitiveValue = ''
    )
    if ([string]::IsNullOrEmpty($Text)) { return '' }
    $out = $Text
    if (-not [string]::IsNullOrEmpty($SensitiveValue)) {
        $out = $out.Replace($SensitiveValue, '[address]')
    }
    # Windows device instance paths and WinRT Bluetooth LE device ids.
    $out = [regex]::Replace($out, '(?i)\\\\\?\\[^\s"''<>]+', '[address]')
    $out = [regex]::Replace($out, '(?i)BluetoothLE#[^\s"''<>]+', '[address]')
    $out = [regex]::Replace($out, '(?i)BTHLE(?:DEVICE)?\\[^\s"''<>]+', '[address]')
    $out = [regex]::Replace($out, '(?i)BTHLEDevice#[^\s"''<>]+', '[address]')
    $out = [regex]::Replace($out, '(?i)\bDEV_[0-9a-f]{12}\b', '[address]')
    # Colon- or hyphen-separated 6-byte Bluetooth / MAC addresses (never inside a UUID).
    $out = [regex]::Replace($out, '(?i)(?<![0-9a-f-])([0-9a-f]{2}[:-]){5}[0-9a-f]{2}(?![0-9a-f-])', '[address]')
    return $out
}

function Get-BleUuidLabel {
    param([string]$Uuid)
    $key = if ($Uuid) { $Uuid.ToLowerInvariant() } else { '' }
    $labels = @{
        '00001800-0000-1000-8000-00805f9b34fb' = 'Generic Access'
        '00001801-0000-1000-8000-00805f9b34fb' = 'Generic Attribute'
        '0000180a-0000-1000-8000-00805f9b34fb' = 'Device Information'
        '0000180f-0000-1000-8000-00805f9b34fb' = 'Battery Service'
        '00001812-0000-1000-8000-00805f9b34fb' = 'Human Interface Device'
        '00010203-0405-0607-0809-0a0b0c0d1912' = 'Private / vendor service (do not write)'
        '00002a00-0000-1000-8000-00805f9b34fb' = 'Device Name'
        '00002a01-0000-1000-8000-00805f9b34fb' = 'Appearance'
        '00002a04-0000-1000-8000-00805f9b34fb' = 'Peripheral Preferred Connection Parameters'
        '00002a05-0000-1000-8000-00805f9b34fb' = 'Service Changed'
        '00002a19-0000-1000-8000-00805f9b34fb' = 'Battery Level'
        '00002a23-0000-1000-8000-00805f9b34fb' = 'System ID (0x2A23)'
        '00002a24-0000-1000-8000-00805f9b34fb' = 'Model Number String'
        '00002a25-0000-1000-8000-00805f9b34fb' = 'Serial Number String (0x2A25)'
        '00002a26-0000-1000-8000-00805f9b34fb' = 'Firmware Revision String'
        '00002a27-0000-1000-8000-00805f9b34fb' = 'Hardware Revision String'
        '00002a28-0000-1000-8000-00805f9b34fb' = 'Software Revision String'
        '00002a29-0000-1000-8000-00805f9b34fb' = 'Manufacturer Name String'
        '00002a4a-0000-1000-8000-00805f9b34fb' = 'HID Information'
        '00002a4b-0000-1000-8000-00805f9b34fb' = 'Report Map'
        '00002a4c-0000-1000-8000-00805f9b34fb' = 'HID Control Point'
        '00002a4d-0000-1000-8000-00805f9b34fb' = 'Report'
        '00002a4e-0000-1000-8000-00805f9b34fb' = 'Protocol Mode'
        '00002a50-0000-1000-8000-00805f9b34fb' = 'PnP ID'
        '00002b29-0000-1000-8000-00805f9b34fb' = 'Client Supported Features'
        '00002b2a-0000-1000-8000-00805f9b34fb' = 'Database Hash'
        '00002b3a-0000-1000-8000-00805f9b34fb' = 'Server Supported Features'
        '00002900-0000-1000-8000-00805f9b34fb' = 'Characteristic Extended Properties'
        '00002901-0000-1000-8000-00805f9b34fb' = 'Characteristic User Description'
        '00002902-0000-1000-8000-00805f9b34fb' = 'Client Characteristic Configuration'
        '00002903-0000-1000-8000-00805f9b34fb' = 'Server Characteristic Configuration'
        '00002904-0000-1000-8000-00805f9b34fb' = 'Characteristic Presentation Format'
        '00002908-0000-1000-8000-00805f9b34fb' = 'Report Reference'
    }
    if ($labels.ContainsKey($key)) { return $labels[$key] }
    return ''
}

function Get-BleReadPolicy {
    param(
        [string]$ServiceUuid,
        [string]$CharUuid,
        [bool]$CanRead,
        [bool]$AllowPrivate
    )
    $svc = if ($ServiceUuid) { $ServiceUuid.ToLowerInvariant() } else { '' }
    $chr = if ($CharUuid) { $CharUuid.ToLowerInvariant() } else { '' }
    if ($chr -eq '00002a25-0000-1000-8000-00805f9b34fb') {
        return [pscustomobject]@{ ShouldRead = $false; Reason = 'not read (Serial Number masked: [address])' }
    }
    if ($chr -eq '00002a23-0000-1000-8000-00805f9b34fb') {
        return [pscustomobject]@{ ShouldRead = $false; Reason = 'not read (System ID masked: [address])' }
    }
    if ($svc -eq '00010203-0405-0607-0809-0a0b0c0d1912' -and -not $AllowPrivate) {
        return [pscustomobject]@{ ShouldRead = $false; Reason = 'not read (private service; pass -ReadPrivate to read)' }
    }
    if (-not $CanRead) {
        return [pscustomobject]@{ ShouldRead = $false; Reason = 'not read (characteristic has no Read property)' }
    }
    return [pscustomobject]@{ ShouldRead = $true; Reason = '' }
}

function Get-RemainingMs {
    param(
        [long]$ElapsedMs,
        [int]$BudgetMs,
        [int]$PerOpMs
    )
    $left = $BudgetMs - $ElapsedMs
    if ($left -le 0) { return 0 }
    if ($left -lt $PerOpMs) { return [int]$left }
    return $PerOpMs
}

function Format-BleBytes {
    param(
        [byte[]]$Bytes,
        [string]$Uuid = '',
        [int]$MaxBytes = 256
    )
    if ($null -eq $Bytes -or $Bytes.Length -eq 0) { return '(empty)' }
    $shown = if ($Bytes.Length -gt $MaxBytes) { $Bytes[0..($MaxBytes - 1)] } else { $Bytes }
    $hex = ($shown | ForEach-Object { '{0:X2}' -f $_ }) -join ' '
    if ($Bytes.Length -gt $MaxBytes) {
        $hex = "$hex ... ($($Bytes.Length) bytes total)"
    }
    $textUuids = @(
        '00002a00-0000-1000-8000-00805f9b34fb',
        '00002a24-0000-1000-8000-00805f9b34fb',
        '00002a26-0000-1000-8000-00805f9b34fb',
        '00002a27-0000-1000-8000-00805f9b34fb',
        '00002a28-0000-1000-8000-00805f9b34fb',
        '00002a29-0000-1000-8000-00805f9b34fb',
        '00002901-0000-1000-8000-00805f9b34fb'
    )
    $key = if ($Uuid) { $Uuid.ToLowerInvariant() } else { '' }
    if ($textUuids -contains $key) {
        $text = [System.Text.Encoding]::UTF8.GetString($Bytes).TrimEnd([char]0)
        $safe = Protect-BleText -Text $text
        return "$hex  (""$safe"")"
    }
    return $hex
}

function Get-BleDescriptorSummary {
    param(
        [string]$Uuid,
        [byte[]]$Bytes
    )
    $key = if ($Uuid) { $Uuid.ToLowerInvariant() } else { '' }
    if ($null -eq $Bytes -or $Bytes.Length -eq 0) { return '(empty)' }
    if ($key -eq '00002902-0000-1000-8000-00805f9b34fb' -and $Bytes.Length -ge 2) {
        $flags = New-Object System.Collections.ArrayList
        $val = [int]$Bytes[0] -bor ([int]$Bytes[1] -shl 8)
        if (($val -band 0x01) -ne 0) { [void]$flags.Add('notify') }
        if (($val -band 0x02) -ne 0) { [void]$flags.Add('indicate') }
        $meaning = if ($flags.Count -gt 0) { $flags -join ', ' } else { 'none' }
        return "$(Format-BleBytes -Bytes $Bytes)  ($meaning)"
    }
    if ($key -eq '00002908-0000-1000-8000-00805f9b34fb' -and $Bytes.Length -ge 2) {
        $type = switch ([int]$Bytes[1]) {
            1 { 'input' }
            2 { 'output' }
            3 { 'feature' }
            default { "type $($Bytes[1])" }
        }
        $id = '0x{0:X2}' -f $Bytes[0]
        return "$(Format-BleBytes -Bytes $Bytes)  (report id $id, $type)"
    }
    return (Format-BleBytes -Bytes $Bytes -Uuid $Uuid)
}

function Format-BleUuidHeading {
    param([string]$Kind, [string]$Uuid, [uint16]$Handle)
    $label = Get-BleUuidLabel -Uuid $Uuid
    $labelText = if ($label) { "  ($label)" } else { '' }
    $handleText = '0x{0:X4}' -f $Handle
    return "${Kind} ${Uuid}${labelText}  [handle ${handleText}]"
}

function Wait-WinRtOp {
    param(
        $Operation,
        [Type]$ResultType,
        [int]$TimeoutMs
    )
    if ($TimeoutMs -le 0) {
        try { $Operation.Cancel() } catch {}
        return [pscustomobject]@{ TimedOut = $true; Value = $null; Error = 'total time budget reached' }
    }
    $task = $script:AsTaskMethod.MakeGenericMethod($ResultType).Invoke($null, @($Operation))
    if (-not $task.Wait($TimeoutMs)) {
        try { $Operation.Cancel() } catch {}
        return [pscustomobject]@{ TimedOut = $true; Value = $null; Error = "timed out after ${TimeoutMs} ms" }
    }
    if ($task.IsFaulted) {
        $msg = if ($task.Exception -and $task.Exception.InnerException) {
            $task.Exception.InnerException.Message
        } else {
            'WinRT operation failed'
        }
        return [pscustomobject]@{ TimedOut = $false; Value = $null; Error = (Protect-BleText -Text $msg) }
    }
    return [pscustomobject]@{ TimedOut = $false; Value = $task.Result; Error = '' }
}

function ConvertFrom-WinRtBuffer {
    param($Buffer)
    if ($null -eq $Buffer) { return [byte[]]@() }
    # PowerShell sees a Windows buffer as a plain COM object and finds no matching ToArray for it.
    # Called through reflection, .NET asks the object for the interface itself.
    $toArray = [System.Runtime.InteropServices.WindowsRuntime.WindowsRuntimeBufferExtensions].GetMethods() |
        Where-Object { $_.Name -eq 'ToArray' -and $_.GetParameters().Count -eq 1 } |
        Select-Object -First 1
    return [byte[]]$toArray.Invoke($null, @($Buffer))
}

function Get-BleMain {
    if ($PSVersionTable.PSEdition -ne 'Desktop' -or $PSVersionTable.PSVersion.Major -ne 5) {
        Write-Output 'Run this script in Windows PowerShell 5.1 (powershell.exe), which supports WinRT Bluetooth LE directly.'
        return 1
    }

    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $null = [Windows.Devices.Bluetooth.BluetoothLEDevice, Windows.Devices.Bluetooth, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.BluetoothCacheMode, Windows.Devices.Bluetooth, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.BluetoothConnectionStatus, Windows.Devices.Bluetooth, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Enumeration.DeviceInformation, Windows.Devices.Enumeration, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Enumeration.DeviceInformationCollection, Windows.Devices.Enumeration, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattDeviceService, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattDeviceServicesResult, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattCharacteristicsResult, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattDescriptorsResult, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattReadResult, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattCharacteristicProperties, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattCommunicationStatus, Windows.Devices.Bluetooth.GenericAttributeProfile, ContentType = WindowsRuntime]
    $null = [Windows.Storage.Streams.IBuffer, Windows.Storage.Streams, ContentType = WindowsRuntime]

    $script:AsTaskMethod = [System.WindowsRuntimeSystemExtensions].GetMethods() |
        Where-Object {
            $_.Name -eq 'AsTask' -and
            $_.IsGenericMethod -and
            $_.GetParameters().Count -eq 1 -and
            $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
        } |
        Select-Object -First 1
    if ($null -eq $script:AsTaskMethod) {
        Write-Output 'Could not locate WindowsRuntimeSystemExtensions.AsTask for WinRT operations.'
        return 1
    }

    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $budgetMs = $TotalTimeoutSeconds * 1000
    $perOpMs = $TimeoutSeconds * 1000
    $uncached = [Windows.Devices.Bluetooth.BluetoothCacheMode]::Uncached
    $statusSuccess = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattCommunicationStatus]::Success
    $statusUnreachable = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattCommunicationStatus]::Unreachable
    $readFlag = [Windows.Devices.Bluetooth.GenericAttributeProfile.GattCharacteristicProperties]::Read

    $device = $null
    $openServices = New-Object System.Collections.ArrayList
    try {
        $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
        $selector = [Windows.Devices.Bluetooth.BluetoothLEDevice]::GetDeviceSelectorFromPairingState($true)
        $findRes = Wait-WinRtOp `
            -Operation ([Windows.Devices.Enumeration.DeviceInformation]::FindAllAsync($selector)) `
            -ResultType ([Windows.Devices.Enumeration.DeviceInformationCollection]) `
            -TimeoutMs $waitMs
        if ($findRes.TimedOut -or $findRes.Error) {
            Write-Output "Could not list paired Bluetooth LE devices: $($findRes.Error)."
            return 1
        }

        $match = $findRes.Value | Where-Object { $_.Name -eq $DeviceName } | Select-Object -First 1
        if ($null -eq $match) {
            $safeName = Protect-BleText -Text $DeviceName
            Write-Output "Device '$safeName' is not paired (or not found among paired Bluetooth LE devices)."
            Write-Output 'Pair it in Windows Bluetooth settings, wake it over Bluetooth, and run this script again.'
            return 2
        }

        $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
        $devRes = Wait-WinRtOp `
            -Operation ([Windows.Devices.Bluetooth.BluetoothLEDevice]::FromIdAsync($match.Id)) `
            -ResultType ([Windows.Devices.Bluetooth.BluetoothLEDevice]) `
            -TimeoutMs $waitMs
        if ($devRes.TimedOut -or $devRes.Error -or $null -eq $devRes.Value) {
            $safeName = Protect-BleText -Text $DeviceName
            $detail = if ($devRes.Error) { " ($($devRes.Error))" } else { '' }
            Write-Output "Device '$safeName' is paired, but could not be opened$detail. It may be asleep, turned off, or out of range."
            return 2
        }
        $device = $devRes.Value

        $safeDeviceName = Protect-BleText -Text $device.Name
        $connStatus = $device.ConnectionStatus.ToString()
        $privMode = if ($ReadPrivate) { 'values read where allowed (-ReadPrivate)' } else { 'metadata only (values not read)' }
        Write-Output "Device: $safeDeviceName"
        Write-Output 'Address: [address]'
        Write-Output 'Device ID: [address]'
        Write-Output "Paired: yes"
        Write-Output "Connection status (before GATT query): $connStatus"
        Write-Output "Private service ($script:PrivateServiceUuid): $privMode"
        Write-Output "Time limit: ${TotalTimeoutSeconds}s total, ${TimeoutSeconds}s per read, no retries"
        Write-Output ''

        $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
        $svcRes = Wait-WinRtOp `
            -Operation ($device.GetGattServicesAsync($uncached)) `
            -ResultType ([Windows.Devices.Bluetooth.GenericAttributeProfile.GattDeviceServicesResult]) `
            -TimeoutMs $waitMs
        if ($svcRes.TimedOut) {
            Write-Output "Device '$safeDeviceName' is paired, but did not answer GATT discovery ($($svcRes.Error)). It may be asleep, turned off, or out of range."
            return 2
        }
        if ($svcRes.Error) {
            Write-Output "GATT service discovery failed: $($svcRes.Error)."
            return 1
        }
        $servicesResult = $svcRes.Value
        if ($servicesResult.Status -eq $statusUnreachable) {
            Write-Output "Device '$safeDeviceName' is paired, but is asleep, turned off, or out of range (GATT status: Unreachable)."
            return 2
        }
        if ($servicesResult.Status -ne $statusSuccess) {
            $proto = if ($null -ne $servicesResult.ProtocolError) { ' (protocol error 0x{0:X2})' -f $servicesResult.ProtocolError } else { '' }
            Write-Output "Could not read GATT services: $($servicesResult.Status)$proto."
            return 1
        }

        foreach ($s in $servicesResult.Services) { [void]$openServices.Add($s) }

        if ($openServices.Count -eq 0) {
            Write-Output "Device '$safeDeviceName' returned no GATT services. It may be asleep or disconnected."
            return 2
        }

        $budgetHit = $false
        foreach ($svc in $openServices) {
            $svcUuid = $svc.Uuid.ToString()
            Write-Output (Format-BleUuidHeading -Kind 'Service' -Uuid $svcUuid -Handle $svc.AttributeHandle)

            $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
            if ($waitMs -le 0) { $budgetHit = $true; break }
            $charRes = Wait-WinRtOp `
                -Operation ($svc.GetCharacteristicsAsync($uncached)) `
                -ResultType ([Windows.Devices.Bluetooth.GenericAttributeProfile.GattCharacteristicsResult]) `
                -TimeoutMs $waitMs
            if ($charRes.TimedOut) {
                Write-Output "  (characteristics skipped: $($charRes.Error))"
                if ($watch.ElapsedMilliseconds -ge $budgetMs) { $budgetHit = $true; break }
                continue
            }
            if ($charRes.Error -or $charRes.Value.Status -ne $statusSuccess) {
                $why = if ($charRes.Error) { $charRes.Error } else { $charRes.Value.Status.ToString() }
                Write-Output "  (characteristics read failed: $why)"
                continue
            }

            foreach ($chr in $charRes.Value.Characteristics) {
                $chrUuid = $chr.Uuid.ToString()
                $props = $chr.CharacteristicProperties
                $canRead = (($props -band $readFlag) -ne 0)
                Write-Output ('  ' + (Format-BleUuidHeading -Kind 'Characteristic' -Uuid $chrUuid -Handle $chr.AttributeHandle))
                Write-Output "    Properties: $props"

                $policy = Get-BleReadPolicy -ServiceUuid $svcUuid -CharUuid $chrUuid -CanRead $canRead -AllowPrivate ([bool]$ReadPrivate)
                if (-not $policy.ShouldRead) {
                    Write-Output "    Value: $($policy.Reason)"
                } else {
                    $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
                    if ($waitMs -le 0) { $budgetHit = $true; break }
                    $valRes = Wait-WinRtOp `
                        -Operation ($chr.ReadValueAsync($uncached)) `
                        -ResultType ([Windows.Devices.Bluetooth.GenericAttributeProfile.GattReadResult]) `
                        -TimeoutMs $waitMs
                    if ($valRes.TimedOut) {
                        Write-Output "    Value: read skipped ($($valRes.Error))"
                        if ($watch.ElapsedMilliseconds -ge $budgetMs) { $budgetHit = $true; break }
                    } elseif ($valRes.Error) {
                        Write-Output "    Value: read failed ($($valRes.Error))"
                    } elseif ($valRes.Value.Status -ne $statusSuccess) {
                        $proto = if ($null -ne $valRes.Value.ProtocolError) { ' (protocol error 0x{0:X2})' -f $valRes.Value.ProtocolError } else { '' }
                        Write-Output "    Value: read failed ($($valRes.Value.Status)$proto)"
                    } else {
                        $bytes = ConvertFrom-WinRtBuffer -Buffer $valRes.Value.Value
                        $formatted = Protect-BleText -Text (Format-BleBytes -Bytes $bytes -Uuid $chrUuid)
                        Write-Output "    Value: $formatted"
                    }
                }

                $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
                if ($waitMs -le 0) { $budgetHit = $true; break }
                $descRes = Wait-WinRtOp `
                    -Operation ($chr.GetDescriptorsAsync($uncached)) `
                    -ResultType ([Windows.Devices.Bluetooth.GenericAttributeProfile.GattDescriptorsResult]) `
                    -TimeoutMs $waitMs
                if ($descRes.TimedOut) {
                    Write-Output "    (descriptors skipped: $($descRes.Error))"
                    if ($watch.ElapsedMilliseconds -ge $budgetMs) { $budgetHit = $true; break }
                    continue
                }
                if ($descRes.Error -or $descRes.Value.Status -ne $statusSuccess) {
                    $why = if ($descRes.Error) { $descRes.Error } else { $descRes.Value.Status.ToString() }
                    Write-Output "    (descriptors read failed: $why)"
                    continue
                }

                foreach ($desc in $descRes.Value.Descriptors) {
                    $descUuid = $desc.Uuid.ToString()
                    Write-Output ('    ' + (Format-BleUuidHeading -Kind 'Descriptor' -Uuid $descUuid -Handle $desc.AttributeHandle))

                    $waitMs = Get-RemainingMs -ElapsedMs $watch.ElapsedMilliseconds -BudgetMs $budgetMs -PerOpMs $perOpMs
                    if ($waitMs -le 0) { $budgetHit = $true; break }
                    $dvalRes = Wait-WinRtOp `
                        -Operation ($desc.ReadValueAsync($uncached)) `
                        -ResultType ([Windows.Devices.Bluetooth.GenericAttributeProfile.GattReadResult]) `
                        -TimeoutMs $waitMs
                    if ($dvalRes.TimedOut) {
                        Write-Output "      Value: read skipped ($($dvalRes.Error))"
                        if ($watch.ElapsedMilliseconds -ge $budgetMs) { $budgetHit = $true; break }
                    } elseif ($dvalRes.Error) {
                        Write-Output "      Value: read failed ($($dvalRes.Error))"
                    } elseif ($dvalRes.Value.Status -ne $statusSuccess) {
                        $proto = if ($null -ne $dvalRes.Value.ProtocolError) { ' (protocol error 0x{0:X2})' -f $dvalRes.Value.ProtocolError } else { '' }
                        Write-Output "      Value: read failed ($($dvalRes.Value.Status)$proto)"
                    } else {
                        $dbytes = ConvertFrom-WinRtBuffer -Buffer $dvalRes.Value.Value
                        $dsummary = Protect-BleText -Text (Get-BleDescriptorSummary -Uuid $descUuid -Bytes $dbytes)
                        Write-Output "      Value: $dsummary"
                    }
                }
                if ($budgetHit) { break }
            }
            Write-Output ''
            if ($budgetHit) { break }
        }

        $elapsed = '{0:0.0}' -f ($watch.ElapsedMilliseconds / 1000.0)
        if ($budgetHit) {
            Write-Output "Stopped at the ${TotalTimeoutSeconds}s time limit after ${elapsed}s (read-only; no writes, no subscriptions, no pairing changes)."
        } else {
            Write-Output "Done in ${elapsed}s (read-only; no writes, no subscriptions, no pairing changes)."
        }
        return 0
    } finally {
        foreach ($s in $openServices) {
            try { $s.Dispose() } catch {}
        }
        if ($null -ne $device) {
            try { $device.Dispose() } catch {}
        }
    }
}

# The function writes its lines to the pipeline and returns the exit code as the last item.
$code = 1
Get-BleMain | ForEach-Object {
    if ($_ -is [int]) { $code = $_ } else { Write-Output $_ }
}
exit $code
