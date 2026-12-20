# PowerShell 7. Start in the repository root with one authorized phone, both
# debug APKs installed, adb on PATH, and the release chat_probe built.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ipaddress]$LocalIP,
    [ValidateSet('idle','text','file','mixed','delay','reject','expire','disconnect','cancel')]
    [string[]]$Modes = @('idle','text','file','mixed'),
    [ValidateRange(1,10)][int]$Rounds = 3,
    [ValidateSet('foreground','home','back','remove','lock')]
    [string]$Background = 'foreground'
)
$ErrorActionPreference = 'Stop'
if ($Background -ne 'foreground' -and ($Modes | Where-Object { $_ -in 'idle','text','cancel' })) {
    throw 'Use foreground for idle, text and interactive cancellation.'
}
if ($Background -eq 'lock' -and ($Modes.Count -ne 1 -or $Rounds -ne 1)) {
    throw 'Unlock the phone between lock trials. Request one mode, one round.'
}
function Start-TrandProcess([string]$Executable, [string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($Executable)
    foreach ($part in $Arguments) { $info.ArgumentList.Add($part) }
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    [Diagnostics.Process]::Start($info)
}

$dir = New-Item -ItemType Directory -Path "target/android-$([guid]::NewGuid().ToString('N'))"
Write-Host "Results in $dir"
foreach ($round in 1..$Rounds) {
    foreach ($mode in $Modes) {
        $log = Join-Path $dir "$mode-$round.log"
        $out = Join-Path $dir "$mode-$round.bin"
        $large = $mode -in 'file','mixed','delay'
        $arguments = @('shell','-T','am','instrument','-w','-r',
            '-e','class','dev.trand.app.PeerTest#desktopRoundTrip',
            '-e','peer','true','-e','profile',$mode,'-e','large',$large.ToString().ToLowerInvariant())
        if ($Background -ne 'foreground') { $arguments += @('-e','background',$Background) }
        $arguments += 'dev.trand.app.test/androidx.test.runner.AndroidJUnitRunner'
        $phone = Start-TrandProcess 'adb.exe' $arguments
        $phoneErr = $phone.StandardError.ReadToEndAsync()
        $peer = $null
        $passed = $false
        try {
            while ($null -ne ($line = $phone.StandardOutput.ReadLine())) {
                if ($line -match 'pair=(trand-chat1-[a-zA-Z0-9_-]+)') {
                    $ticket = $Matches[1]
                    $peer = Start-TrandProcess 'target/release/examples/chat_probe.exe' @(
                        'profile', $LocalIP.ToString(), $mode, $out)
                    $peer.StandardInput.WriteLine($ticket)
                    $peer.StandardInput.Close()
                    $stdout = $peer.StandardOutput.ReadToEndAsync()
                    $stderr = $peer.StandardError.ReadToEndAsync()
                    continue
                }
                if ($line -match 'trand-chat1-|trand-pair1-') { continue }
                Add-Content -LiteralPath $log -Value $line
                if ($line -match 'OK \(1 test\)') { $passed = $true }
                if ($line -match 'action=(home|back|lock)$') {
                    $key = @{home='KEYCODE_HOME'; back='KEYCODE_BACK'; lock='KEYCODE_SLEEP'}[$Matches[1]]
                    adb shell input keyevent $key
                }
                if ($mode -eq 'cancel' -and $line -match 'sample=file') {
                    Write-Host 'Tap End session, then cancel and exit on the phone.'
                }
            }
            $phone.WaitForExit()
            Add-Content $log $phoneErr.Result
            if (!$peer -or !$peer.WaitForExit(45000)) { throw "Probe unavailable or timed out. See $log" }
            Add-Content $log $stdout.Result
            Add-Content $log $stderr.Result
            if (!$passed -or $phone.ExitCode -or $peer.ExitCode) { throw "Trial failed. See $log" }
            if ($large) {
                # Independent SHA-256 of 1 GiB of zero bytes.
                if ((Get-FileHash -LiteralPath $out).Hash -ne '49BC20DF15E412A64472421E13FE86FF1C5165E18B2AFCCF160D4DC19FE68A14') { throw "Mismatch in $out" }
                Add-Content $log 'SHA-256 OK'
                Remove-Item -LiteralPath $out
            }
            Write-Host "Passed $mode $round"
        } finally {
            foreach ($child in @($phone, $peer)) {
                if ($child) {
                    if (!$child.HasExited) { $child.Kill() }
                    $child.Dispose()
                }
            }
        }
    }
}
