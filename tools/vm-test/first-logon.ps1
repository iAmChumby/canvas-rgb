# Runs once inside the virtual PC: a way in over SSH, and no sleeping screen. Installs no runtime.
Start-Transcript C:\first-logon.log
powercfg /change monitor-timeout-ac 0
powercfg /change standby-timeout-ac 0
Set-LocalUser -Name tester -PasswordNeverExpires $true
Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
Set-Service sshd -StartupType Automatic
Start-Service sshd
if (-not (Get-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -ErrorAction SilentlyContinue)) {
    New-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -DisplayName 'OpenSSH Server' -Direction Inbound -Protocol TCP -LocalPort 22 -Action Allow
}
# The evaluation's network is "public", where the built-in rule does not apply.
Set-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -Profile Any
Get-Service sshd
Stop-Transcript
