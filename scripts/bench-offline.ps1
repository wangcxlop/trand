#requires -Version 7.2
# Start this locally before disconnecting. A remote session can disappear with the uplink.
[CmdletBinding()]
param([ValidateSet('on', 'off', 'unknown')][string]$Tun = 'unknown')
$ErrorActionPreference = 'Stop'
function Test-Uplink {
    foreach ($hostName in 'github.com', 'crates.io') {
        $socket = [Net.Sockets.TcpClient]::new()
        try {
            if ($socket.ConnectAsync($hostName, 443).Wait(3000) -and $socket.Connected) { return $true }
        } catch [AggregateException] {
            # A failed DNS lookup or a refused connection is not evidence of Internet access.
        } finally { $socket.Dispose() }
    }
    return $false
}
if (!(Test-Uplink)) { throw 'Start with an accessible Internet connection for a control check.' }
$null = Read-Host 'Disconnect Internet manually, keep this terminal open, then press Enter'
try {
    if (Test-Uplink) { throw 'Internet is still reachable. No offline run recorded.' }
    foreach ($tool in 'sendme', 'trand') {
        & "$PSScriptRoot/bench-windows.ps1" -Tool $tool -Network offline -Tun $Tun
        if (Test-Uplink) { throw 'Internet returned. Discard this offline run.' }
    }
} finally {
    Write-Host 'Restore your network and original Clash TUN state now.'
}
