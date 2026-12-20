# Requires a paired test device with both debug APKs installed and no active session.
# Run with pwsh from the repository root. Never log the raw instrumentation output.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ipaddress]$LocalIP,
    [ValidateRange(1,3)][int]$Parallelism=3,
    [string]$Adb='adb.exe'
)
$ErrorActionPreference='Stop'
function Start-TrandBatchProcess([string]$Executable, [string[]]$Arguments) {
    $info=[Diagnostics.ProcessStartInfo]::new($Executable)
    foreach ($part in $Arguments) { $info.ArgumentList.Add($part) }
    $info.UseShellExecute=$false
    $info.CreateNoWindow=$true
    $info.RedirectStandardOutput=$true
    $info.RedirectStandardInput=$true
    $info.RedirectStandardError=$true
    [Diagnostics.Process]::Start($info)
}
$probe=Resolve-Path target/release/examples/batch_probe.exe
$phone=Start-TrandBatchProcess $Adb @('shell','-T','am','instrument','-w','-r',
    '-e','class','dev.trand.app.PeerTest#desktopRoundTrip','-e','peer','true',
    '-e','profile','batch','-e','large','true','dev.trand.app.test/androidx.test.runner.AndroidJUnitRunner')
$phoneError=$phone.StandardError.ReadToEndAsync()
$peer=$null
$ok=$false
try {
    while ($null -ne ($line=$phone.StandardOutput.ReadLine())) {
        if ($line -match 'pair=(trand-chat1-[a-zA-Z0-9_-]+)') {
            $ticket=$Matches[1]
            $peer=Start-TrandBatchProcess $probe @('join',$LocalIP.ToString(),'1024',"$Parallelism")
            $peer.StandardInput.WriteLine($ticket)
            $peer.StandardInput.Close()
            $log=$peer.StandardError.ReadToEndAsync()
        } elseif ($line -match 'sample=(sent|received) pss=\d+ native=\d+') {
            $Matches[0]
        } elseif ($line -match 'OK \(1 test\)') {
            $ok=$true
        }
    }
    $phone.WaitForExit()
    if ($peer -and $peer.WaitForExit(15000)) {
        $log.Result
        if ($peer.ExitCode -eq 0 -and $ok -and $phone.ExitCode -eq 0) { return }
    }
    throw "Batch round trip failed. $($phoneError.Result)"
} finally {
    foreach ($process in $phone,$peer) {
        if ($process) {
            if (!$process.HasExited) { $process.Kill() }
            $process.Dispose()
        }
    }
}
