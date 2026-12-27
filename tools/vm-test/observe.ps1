# Runs on the virtual PC's desktop, elevated, as a scheduled task. It only looks: every second it writes
# the setup and uninstall windows (texts, buttons, where they are), every top window's title, whether a
# permission prompt is up, and the exit code of each setup or uninstall process that ended.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
# Without this, positions come back divided by the screen scaling and clicks miss.
Add-Type -Namespace VmTest -Name Dpi -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();'
$null = [VmTest.Dpi]::SetProcessDPIAware()
$pattern = '^(canvas-rgb-setup|unins|_unins|_iu)'
$held = @{}
$ended = @()
$auto = [System.Windows.Automation.AutomationElement]
while ($true) {
    foreach ($p in Get-Process -EA 0 | Where-Object Name -match $pattern) {
        if (-not $held[$p.Id]) { $null = $p.Handle; $held[$p.Id] = @{ process = $p; started = $p.StartTime.Ticks; done = $false } }
    }
    foreach ($h in $held.Values) {
        if (-not $h.done -and $h.process.HasExited) {
            $h.done = $true
            $ended += @{ name = $h.process.Name; pid = $h.process.Id; started = $h.started; exit = $h.process.ExitCode }
        }
    }
    $windows = @(); $titles = @()
    foreach ($w in $auto::RootElement.FindAll('Children', [System.Windows.Automation.Condition]::TrueCondition)) {
        try {
            $name = (Get-Process -Id $w.Current.ProcessId -EA Stop).Name
            if ($w.Current.Name) { $titles += @{ process = $name; title = $w.Current.Name } }
            if ($name -notmatch $pattern) { continue }
            $items = @()
            foreach ($e in $w.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)) {
                $c = $e.Current
                if ($c.IsOffscreen) { continue }
                $text = $c.Name
                $value = $null
                if ($e.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$value) -and $value.Current.Value) { $text = "$text $($value.Current.Value)" }
                $r = $c.BoundingRectangle
                if ($r.IsEmpty) { continue }
                $items += @{ type = ($c.ControlType.ProgrammaticName -replace 'ControlType\.'); text = $text; enabled = $c.IsEnabled
                    x = [int]($r.X + $r.Width / 2); y = [int]($r.Y + $r.Height / 2) }
            }
            $windows += @{ title = $w.Current.Name; process = $name; items = $items }
        } catch { }
    }
    $state = @{ windows = $windows; titles = $titles; ended = $ended
        alive = @(Get-Process -EA 0 | Where-Object Name -match $pattern | ForEach-Object Name)
        consent = [bool](Get-Process consent -EA 0) }
    $state | ConvertTo-Json -Depth 6 -Compress | Set-Content C:\vmtest\state.tmp -Encoding UTF8
    Move-Item C:\vmtest\state.tmp C:\vmtest\state.json -Force -EA 0
    Start-Sleep -Milliseconds 700
}
