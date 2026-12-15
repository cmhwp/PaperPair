#Requires -RunAsAdministrator
# Run once, only on a trusted local subnet. Creates a single program-specific rule.
param(
    [Parameter(Mandatory=$true)][ipaddress]$Address,
    [ValidateRange(16,30)][int]$Prefix = 24,
    [ValidateRange(1,65535)][int]$Port = 47832,
    [switch]$Disable
)
$ErrorActionPreference = 'Stop'
$name = "PaperPair-Private-$Port"
$ip = $Address.IPAddressToString
if ($Address.AddressFamily -ne [Net.Sockets.AddressFamily]::InterNetwork -or
    $ip -notmatch '^(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.)') {
    throw 'Use a private IPv4 address.'
}
$existing = Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
if ($Disable) {
    if ($existing) { Disable-NetFirewallRule -Name $name | Out-Null }
    return
}
$adapter = Get-NetIPAddress -AddressFamily IPv4 -IPAddress $ip -AddressState Preferred
if ($adapter.Count -gt 1 -or $adapter.PrefixLength -ne $Prefix) {
    throw 'The address and prefix must match a single active local interface.'
}
$profile = (Get-NetConnectionProfile -InterfaceIndex $adapter.InterfaceIndex).NetworkCategory.ToString()
if ($profile -eq 'DomainAuthenticated') { $profile = 'Domain' }
$bytes = $Address.GetAddressBytes()
for ($i = 0; $i -lt 4; $i++) {
    $bits = [Math]::Min(8, [Math]::Max(0, $Prefix - 8*$i))
    $bytes[$i] = $bytes[$i] -band (255 -shl (8-$bits))
}
$network = ([ipaddress]::new($bytes)).IPAddressToString + '/' + $Prefix
$program = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\target\workbench\debug\paperpair.exe')).Path
if ($existing) { throw "Rule $name already exists. Check its scope before enabling it." }
New-NetFirewallRule -Name $name -DisplayName "PaperPair HTTPS ($ip, $network)" -Direction Inbound -Protocol TCP -Action Allow -Enabled True -Profile $profile -LocalAddress $ip -RemoteAddress $network -InterfaceAlias $adapter.InterfaceAlias -Program $program -LocalPort $Port -EdgeTraversalPolicy Block | Out-Null
