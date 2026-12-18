#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('sendme', 'trand')][string]$Tool,
    [ValidateSet('on', 'off', 'unknown')][string]$Tun = 'unknown',
    [ValidateSet('online', 'offline', 'restricted')][string]$Network = 'online',
    [ValidateRange(1, 100)][int]$Runs = 3,
    [switch]$Interrupt,
    [ValidateSet('loopback', 'send', 'receive')][string]$Role = 'loopback',
    [string]$File,
    [ipaddress]$BindAddress,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedBlake3,
    [switch]$TicketFromStdin,
    [switch]$ReceiverTicket,
    [ValidateSet('small', 'large', 'both')][string]$Size = 'both'
)
$ErrorActionPreference = 'Stop'
if ($Role -ne 'loopback' -and (!$File -or !$BindAddress)) {
    throw 'Peer trials require -File and -BindAddress.'
}
if ($Role -eq 'receive' -and !$ExpectedBlake3) { throw 'Provide the source hash with -ExpectedBlake3.' }
if ($ReceiverTicket -and ($Tool -ne 'trand' -or $Role -eq 'loopback')) {
    throw '-ReceiverTicket requires a Trand peer trial.'
}
$listener = if ($ReceiverTicket) { 'receive' } else { 'send' }
if ($TicketFromStdin -and $Role -in 'loopback',$listener) { throw 'Only the connecting peer reads a ticket.' }
if ($Role -ne 'loopback' -and $Interrupt) { throw '-Interrupt is a loopback-only test.' }
if ($Role -eq 'loopback' -and ($File -or $BindAddress -or $ExpectedBlake3)) {
    throw 'Use -Role send or receive for a peer trial.'
}
if ($BindAddress -and $BindAddress.AddressFamily -ne 'InterNetwork') {
    throw 'Use the IPv4 address of the network interface being tested.'
}
$root = Split-Path $PSScriptRoot
$bench = Join-Path $root 'target/bench'
$inputDir = Join-Path $bench 'input'
$null = New-Item -ItemType Directory -Force -Path $inputDir
function Find-Binary($Name) {
    $local = Join-Path $bench "tools/$Name.exe"
    if (Test-Path -LiteralPath $local) { return $local }
    return (Get-Command "$Name.exe" -CommandType Application -ErrorAction Stop).Source
}
$b3 = Find-Binary b3sum
$exe = if ($Tool -eq 'trand') { (Resolve-Path "$root/target/release/trand.exe").Path } else { Find-Binary sendme }
$version = & $exe --version
$hashVersion = & $b3 --version
if ($Tool -eq 'sendme' -and $version -ne 'sendme 0.37.2') { throw 'Expected sendme 0.37.2' }
$runRoot = Join-Path $bench "$Tool-$(Get-Date -Format yyyyMMdd-HHmmss)-$([guid]::NewGuid().ToString('N').Substring(0,6))"
$null = New-Item -ItemType Directory -Path $runRoot
Write-Host "Output $runRoot ($version, $hashVersion)"

function Get-TestFile([int]$Size) {
    $path = Join-Path $inputDir "random-$Size.bin"
    if (!(Test-Path -LiteralPath $path)) {
        $file = [IO.File]::Open($path, 'CreateNew')
        try {
            $buffer = [byte[]]::new([Math]::Min($Size, 1MB))
            while ($file.Position -lt $Size) {
                [Security.Cryptography.RandomNumberGenerator]::Fill($buffer)
                $file.Write($buffer)
            }
        } finally { $file.Dispose() }
    }
    if ((Get-Item -LiteralPath $path).Length -ne $Size) { throw "Bad input size $path" }
    return $path
}
function Get-Digest($Path) {
    $hash = & $b3 --no-names $Path
    if ($LASTEXITCODE -ne 0 -or $hash -notmatch '^[0-9a-f]{64}$') { throw 'b3sum failed' }
    return $hash
}
function Start-TransferProcess($Directory, $Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.WorkingDirectory = $Directory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    return [Diagnostics.Process]::Start($info)
}
function Read-ListenerTicket($Process) {
    $ready = [Diagnostics.Stopwatch]::StartNew()
    do {
        $line = $Process.StandardOutput.ReadLineAsync()
        if (!$line.Wait(30000) -or $null -eq $line.Result -or $ready.Elapsed.TotalSeconds -gt 60) {
            throw 'Listener did not issue a ticket. Check bind address and permissions.'
        }
    } until ($line.Result -match '(?:sendme receive (blob[a-zA-Z0-9]+)|^ticket=(\S+)$)')
    return ($Matches[1] ?? $Matches[2])
}
function Get-TransferStats([string]$Log) {
    $stats = [ordered]@{path='unknown'}
    foreach ($key in 'bind_ms','handshake_ms','data_ms','startup_ms','save_ms','confirm_ms','shutdown_ms','runtime_stop_ms','cli_ms','mib_s') {
        $stats[$key] = if ($Log -match "\b$key=([\d.]+)") {
            [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture)
        }
    }
    if ($Log -match '\bpath=(direct|relay|unknown)\b') { $stats.path = $Matches[1] }
    elseif ($Log -match 'connected directly') { $stats.path = 'direct' }
    elseif ($Log -match 'connected via relay') { $stats.path = 'relay' }
    if ($Tool -eq 'sendme' -and $Log -match '\(([\d.]+) (KiB|MiB|GiB)/s\)') {
        $stats.mib_s = [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) *
            @{KiB=1/1024;MiB=1;GiB=1024}[$Matches[2]]
    }
    return $stats
}
function Remove-SendmeStores($Directory) {
    $resolved = (Resolve-Path -LiteralPath $Directory).ProviderPath
    $runPrefix = (Resolve-Path -LiteralPath $runRoot).ProviderPath + [IO.Path]::DirectorySeparatorChar
    foreach ($store in (Get-ChildItem -LiteralPath $resolved -Directory -Force -Filter '.sendme-send-*')) {
        if ($store.FullName.StartsWith($runPrefix, [StringComparison]::OrdinalIgnoreCase) -and
            $store.Parent.FullName -eq $resolved -and $store.Name -match '^\.sendme-send-[a-f0-9]+$' -and !$store.LinkType) {
            Remove-Item -LiteralPath $store.FullName -Recurse -Force
        }
    }
}
function Invoke-PeerTrial {
    $process = $ticket = $peak = $null
    $stage = 'setup'
    $result = [ordered]@{
        scope='peer'; role=$Role; listener=$listener; tool=$version; network=$Network; tun=$Tun; b3sum=$hashVersion
        status='failed'; stage=$stage; path='unknown'; bytes=$null; blake3=$null
        process_ms=$null; e2e_mib_s=$null; peak_working_set_bytes=$null
    }
    $work = $runRoot
    try {
        $path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($File)
        $common = if ($Tool -eq 'sendme') {
            @('--relay','disabled','--magic-ipv4-addr',('{0}:0' -f $BindAddress),'--magic-ipv6-addr','[::1]:0')
        } else { @('--bind', $BindAddress.ToString()) }
        if ($Role -eq 'send') {
            if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw 'Missing source file.' }
            $result.bytes = (Get-Item -LiteralPath $path).Length
            $result.blake3 = Get-Digest $path
            Write-Host "bytes=$($result.bytes) blake3=$($result.blake3)"
            $processArgs = @('send', $path) + $common
            if ($Tool -eq 'sendme') { $processArgs += @('--ticket-type', 'addresses') }
        } else {
            $work = [IO.Path]::GetDirectoryName($path)
            if (!(Test-Path -LiteralPath $work -PathType Container)) { throw 'Create the destination directory first.' }
            if (Test-Path -LiteralPath $path) { throw 'Destination already exists.' }
            if ($Tool -eq 'sendme' -and @(Get-ChildItem -LiteralPath $work -Force).Count) {
                throw 'Sendme needs a fresh receive directory and the same filename as the source.'
            }
            $processArgs = @('receive') + $common
            $processArgs += if ($Tool -eq 'sendme') { @('-v') } else { @('--out', $path) }
            if ($ReceiverTicket) { $processArgs += '--listen' }
        }
        if ($Role -ne $listener) {
            $ticket = if ($TicketFromStdin) { [Console]::ReadLine() } else {
                Read-Host -MaskInput 'Paste the ticket value'
            }
            $pattern = if ($ReceiverTicket) { '^trand2-[A-Za-z0-9_-]+$' }
                elseif ($Tool -eq 'trand') { '^trand1-[A-Za-z0-9_-]+$' } else { '^blob[A-Za-z0-9]+$' }
            if (!$ticket -or $ticket -cnotmatch $pattern) { throw 'Invalid ticket format.' }
            if ($ReceiverTicket) { $processArgs += @('--to', $ticket) } else { $processArgs += $ticket }
        }
        $stage = if ($Role -eq $listener) { 'ticket' } else { 'connect or transfer' }
        $process = Start-TransferProcess $work $processArgs
        $err = $process.StandardError.ReadToEndAsync()
        if ($Role -eq $listener) {
            $ticket = Read-ListenerTicket $process
            Write-Host "ticket=$ticket"
            $stage = 'transfer or confirm'
        }
        $out = $process.StandardOutput.ReadToEndAsync()
        if ($Role -eq 'send' -and $Tool -eq 'sendme') {
            $null = Read-Host 'After the peer verifies BLAKE3, press Enter to stop this sender'
            $process.Refresh()
            if ($process.HasExited) { throw 'Sendme stopped before confirmation.' }
            $peak = $process.PeakWorkingSet64
            $process.Kill()
            $process.WaitForExit()
            $result.status = 'sender stopped manually'
        } else {
            while (!$process.HasExited) {
                if (([DateTime]::Now - $process.StartTime).TotalMinutes -gt 5) { throw 'Transfer timed out.' }
                $process.Refresh()
                if (!$process.HasExited) { $peak = [Math]::Max([long]$peak, $process.PeakWorkingSet64) }
                $null = $process.WaitForExit(15)
            }
            $process.WaitForExit()
            $result.process_ms = [Math]::Round(($process.ExitTime - $process.StartTime).TotalMilliseconds, 3)
            if ($process.ExitCode -ne 0) {
                $reason = if ($ticket) { $err.Result.Replace($ticket, '[redacted]').Trim() }
                if ($reason -match 'binding timed out|cannot bind') { $stage = 'bind' }
                elseif ($reason -match 'handshake timed out|cannot connect') { $stage = 'handshake' }
                elseif ($reason -match 'confirmation|did not confirm') { $stage = 'confirmation' }
                throw "Transfer exited $($process.ExitCode). $reason"
            }
            $result.status = 'ok'
        }
        $stats = Get-TransferStats ($out.Result + [Environment]::NewLine + $err.Result)
        foreach ($key in $stats.Keys) { $result[$key] = $stats[$key] }
        if ($Role -eq 'receive') {
            $stage = 'verify'
            $result.bytes = (Get-Item -LiteralPath $path).Length
            $result.blake3 = Get-Digest $path
            if ($result.blake3 -ine $ExpectedBlake3) { throw 'BLAKE3 verification failed.' }
            if ($result.process_ms -gt 0) {
                $result.e2e_mib_s = [Math]::Round($result.bytes / 1MB * 1000 / $result.process_ms, 3)
            }
            Write-Host "bytes=$($result.bytes) blake3=$($result.blake3) BLAKE3 OK"
        }
        $result.stage = 'complete'
    } catch {
        $result.status = 'failed'
        $result.stage = $stage
        throw
    } finally {
        if ($null -ne $process) {
            if (!$process.HasExited) { $process.Kill(); $process.WaitForExit() }
            $process.Dispose()
        }
        $result.peak_working_set_bytes = $peak
        [pscustomobject]$result | Export-Csv (Join-Path $runRoot 'peer.csv')
        [pscustomobject]$result | Format-List | Out-Host
        if ($Role -eq 'send' -and $Tool -eq 'sendme') { Remove-SendmeStores $work }
    }
}
function Get-TempSize($Directory, $OutputName) {
    [long]$sum = 0
    foreach ($file in [IO.Directory]::EnumerateFiles($Directory, '*', [IO.SearchOption]::AllDirectories)) {
        if ($file -eq $OutputName) { continue }
        try { $sum += [IO.FileInfo]::new($file).Length } catch [IO.FileNotFoundException] { }
    }
    return $sum
}
function Invoke-Trial([int]$Size, [int]$Round) {
    $source = Get-TestFile $Size
    $expected = Get-Digest $source
    $trial = Join-Path $runRoot "$Size-$Round"
    $tx = (New-Item -ItemType Directory -Path "$trial/tx").FullName
    $rx = (New-Item -ItemType Directory -Path "$trial/rx").FullName
    $destination = Join-Path $rx (Split-Path $source -Leaf)
    $common = @('--relay','disabled','--magic-ipv4-addr','127.0.0.1:0','--magic-ipv6-addr','[::1]:0')
    $sendArgs = if ($Tool -eq 'sendme') { @('send',$source,'--ticket-type','addresses') + $common }
                else { @('send',$source,'--bind','127.0.0.1') }
    $sender = $receiver = $null
    $txPeak = $rxPeak = $txDisk = $rxDisk = 0L
    $samples = [Collections.Generic.List[object]]::new()
    $killed = $false
    $killedAt = 0L
    try {
        $sender = Start-TransferProcess $tx $sendArgs
        $senderError = $sender.StandardError.ReadToEndAsync()
        $ticket = Read-ListenerTicket $sender
        $senderOutput = $sender.StandardOutput.ReadToEndAsync()
        $recvArgs = if ($Tool -eq 'sendme') { @('receive',$ticket,'-v') + $common }
                    else { @('receive',$ticket,'--out',$destination,'--bind','127.0.0.1') }
        $txDisk = Get-TempSize $tx ''
        $txPeak = $sender.PeakWorkingSet64
        $receiver = Start-TransferProcess $rx $recvArgs
        $receiverError = $receiver.StandardError.ReadToEndAsync()
        $receiverOutput = $receiver.StandardOutput.ReadToEndAsync()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (!$receiver.HasExited) {
            if ($clock.Elapsed.TotalSeconds -gt 180) { throw 'Receiver timed out' }
            $receiver.Refresh()
            $sender.Refresh()
            if (!$sender.HasExited) { $txPeak = [Math]::Max($txPeak, $sender.PeakWorkingSet64) }
            if (!$receiver.HasExited) { $rxPeak = [Math]::Max($rxPeak, $receiver.PeakWorkingSet64) }
            try {
                $temp = Get-TempSize $rx $destination
                $rxDisk = [Math]::Max($rxDisk, $temp)
                $txDisk = [Math]::Max($txDisk, (Get-TempSize $tx ''))
            } catch [IO.DirectoryNotFoundException] { continue }
            $samples.Add([pscustomobject]@{ms=$clock.ElapsedMilliseconds; txPeak=$txPeak; rxPeak=$rxPeak; rxTemp=$temp})
            if ($Interrupt -and !$killed -and $temp -gt 16MB -and $temp -lt $Size -and !$sender.HasExited) {
                $killedAt = $temp
                $sender.Kill()
                $killed = $true
            }
            $null = $receiver.WaitForExit(15)
        }
        $receiver.WaitForExit()
        $ms = ($receiver.ExitTime - $receiver.StartTime).TotalMilliseconds
        $samples | Export-Csv "$trial/samples.csv"
        $log = $receiverOutput.Result + "`n" + $receiverError.Result
        $remaining = Get-TempSize $rx $destination
        if ($Interrupt) {
            if (!$killed -or !$receiver.ExitCode -or (Test-Path -LiteralPath $destination)) { throw 'Interruption test failed' }
            [pscustomobject]@{
                tool=$version; tun=$Tun; network=$Network; bytes=$Size; interrupted_at=$killedAt
                receiver_exit=$receiver.ExitCode; rx_left=$remaining; final_file=$false
            } | Export-Csv "$runRoot/interruption.csv"
            Write-Host "Interrupted sender, receiver exit $($receiver.ExitCode), residual bytes $remaining, no final file."
            if ($Tool -eq 'trand' -and $remaining -ne 0) { throw 'Partial Trand file remains' }
            return
        }
        if ($receiver.ExitCode -ne 0) {
            $reason = if ($Tool -eq 'trand') { $receiverError.Result.Replace($ticket, '[redacted]').Trim() }
                      else { 'Check the network and tool versions.' }
            throw "Receiver exit $($receiver.ExitCode). $reason"
        }
        $stats = Get-TransferStats $log
        if ($Tool -eq 'trand') {
            if (!$sender.WaitForExit(15000) -or $sender.ExitCode -ne 0) { throw 'Sender did not receive confirmation' }
            if ($stats.path -ne 'direct' -or $null -eq $stats.handshake_ms) { throw 'Missing direct transfer statistics' }
            if (!$log.Contains($expected) -or !$senderOutput.Result.Contains($expected)) { throw 'Wrong internal hash' }
        }
        $received = Get-Digest $destination
        if ($received -ne $expected -or (Get-Item -LiteralPath $destination).Length -ne $Size) { throw 'File mismatch' }
        $result = [pscustomobject]@{
            scope='loopback'; tool=$version; b3sum=$hashVersion; tun=$Tun; network=$Network; bytes=$Size; round=$Round
            path=$stats.path; bind_ms=$stats.bind_ms; handshake_ms=$stats.handshake_ms; data_ms=$stats.data_ms; tool_mib_s=$stats.mib_s
            startup_ms=$stats.startup_ms; save_ms=$stats.save_ms; confirm_ms=$stats.confirm_ms
            shutdown_ms=$stats.shutdown_ms; runtime_stop_ms=$stats.runtime_stop_ms; cli_ms=$stats.cli_ms
            receive_ms=[Math]::Round($ms,3); e2e_mib_s=[Math]::Round($Size/1MB*1000/$ms,3)
            tx_peak=$txPeak; rx_peak=$rxPeak; tx_temp=$txDisk; rx_temp=$rxDisk; rx_left=$remaining
            source_blake3=$expected; received_blake3=$received
        }
        $result | Export-Csv "$runRoot/results.csv" -Append
        Write-Host "$Size #$Round $($stats.path), receiver $($result.receive_ms) ms, BLAKE3 OK"
        Remove-Item -LiteralPath $destination
    } finally {
        foreach ($process in @($sender,$receiver)) {
            if ($null -ne $process) {
                if (!$process.HasExited) { $process.Kill(); $process.WaitForExit() }
                $process.Dispose()
            }
        }
        # Sendme stays available for more clients until stopped. Only clean this trial's generated store.
        if ($Tool -eq 'sendme') { Remove-SendmeStores $tx }
    }
}
if ($Role -ne 'loopback') { Invoke-PeerTrial; return }
if ($Interrupt) { Invoke-Trial (1GB) 1; return }
$sizes = switch ($Size) { small { 4096 } large { 1GB } both { 4096; 1GB } }
foreach ($bytes in $sizes) {
    for ($i = 1; $i -le $Runs; $i++) { Invoke-Trial $bytes $i }
}
