#requires -Version 7.2
# Windows controller. SSH carries tickets and measurements only.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ipaddress]$WindowsIP,
    [Parameter(Mandatory)][ipaddress]$MacIP,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$')][string]$MacUser,
    [ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$')][string]$MacRepo='trand',
    [Parameter(Mandatory)][ValidateSet('on','off')][string]$WindowsTun,
    [Parameter(Mandatory)][ValidateSet('on','off')][string]$MacTun,
    [ValidateSet('online','offline')][string]$Network='online',
    [ValidateRange(1,10)][int]$Rounds=1,
    [ValidateSet('sendme','trand')][string[]]$Tools=@('sendme','trand'),
    [ValidateSet('4096','1073741824')][string[]]$Sizes=@('4096','1073741824'),
    [scriptblock]$CheckState
)
$ErrorActionPreference='Stop'
if ($WindowsIP.AddressFamily -ne 'InterNetwork' -or $MacIP.AddressFamily -ne 'InterNetwork') { throw 'Use LAN IPv4 addresses.' }
if ($Network -eq 'offline' -and !$CheckState) { throw 'An offline run requires an uplink guard.' }
$root=Split-Path $PSScriptRoot
$bench=Join-Path $root 'target/bench'
$run='pair-'+[guid]::NewGuid().ToString('N').Substring(0,12)
$dir=(New-Item -ItemType Directory "$bench/$run").FullName
$sshArgs=@('-o',"UserKnownHostsFile=$bench/mac_known_hosts",'-o','StrictHostKeyChecking=yes',
    '-o','BatchMode=yes','-o','ConnectTimeout=6','-o','ServerAliveInterval=5','-o','ServerAliveCountMax=3',"$MacUser@$MacIP")
$prefix="cd $MacRepo && export PATH=`$PWD/target/bench/tools/bin:`$PWD/target/release:`$PATH && "
function Start-Peer($Program,$Arguments,$Work) {
    $info=[Diagnostics.ProcessStartInfo]::new($Program)
    $info.UseShellExecute=$false
    $info.WorkingDirectory=$Work
    $info.RedirectStandardInput=$info.RedirectStandardError=$info.RedirectStandardOutput=$true
    foreach($a in $Arguments){$info.ArgumentList.Add($a)}
    [Diagnostics.Process]::Start($info)
}
function Get-Field($Log,$Pattern) {
    $match=[regex]::Match($Log,$Pattern)
    if($match.Success){$match.Groups[1].Value}
}
function Get-HashValue($File) {
    $digest=& "$bench/tools/b3sum.exe" --no-names $File
    if($LASTEXITCODE -or $digest -notmatch '^[a-f0-9]{64}$'){throw 'BLAKE3 failed'}
    $digest
}
function Invoke-Pair($Tool,[long]$Size,$FromMac,$Round) {
    $name="random-$Size.bin"
    $src="$bench/input/$name"
    $id="$Round-$Tool-$Size-$FromMac"
    $work=(New-Item -ItemType Directory "$dir/$id").FullName
    $remote="target/bench/$run/$id"
    $isTrand=$Tool -eq 'trand'
    $exe=if($isTrand){"$root/target/release/trand.exe"}else{"$bench/tools/sendme.exe"}
    $opts=if($isTrand){'--bind',"$WindowsIP"}else{'--relay','disabled','--magic-ipv4-addr',"${WindowsIP}:0",'--magic-ipv6-addr','[::1]:0'}
    $role=if($FromMac){'send'}else{'receive'}
    $file=if($FromMac){"target/bench/input/$name"}else{"$remote/$name"}
    $listen=if($isTrand -and !$FromMac){1}else{0}
    $cmd=$prefix+"mkdir -p target/bench/$run && mkdir $remote && NETWORK=$Network TUN=$MacTun STOP_ON_EOF=1 RECEIVER_TICKET=$listen bash scripts/bench-macos.sh $Tool $role $file $MacIP"
    $row=[ordered]@{
        round=$Round; tool=$Tool; from=if($FromMac){'Mac'}else{'Windows'}; bytes=$Size
        network=$Network; win_tun=$WindowsTun; mac_tun=$MacTun; status='failed'; stage='source'
        path='unknown'; digest=$null; win_peak=0L; mac_rss=$null; receiver_ms=$null; mib_s=$null
    }
    $w=$m=$null
    $winFirst=!$isTrand -and !$FromMac
    try {
        if((Get-Item -LiteralPath $src).Length -ne $Size){throw 'Bad sample length'}
        $hash=Get-HashValue $src
        $row.stage='ticket'
        if($winFirst){
            $w=Start-Peer $exe (@('send',$src,'--ticket-type','addresses')+$opts) $work
            $we=$w.StandardError.ReadToEndAsync()
            $issuer=$w
        }else{
            $m=Start-Peer ssh ($sshArgs+@($cmd)) $work
            $me=$m.StandardError.ReadToEndAsync()
            $issuer=$m
        }
        $seen=$false
        $clock=[Diagnostics.Stopwatch]::StartNew()
        do {
            $line=$issuer.StandardOutput.ReadLineAsync()
            if(!$line.Wait(45000) -or $null -eq $line.Result -or $clock.Elapsed.TotalSeconds -gt 60){throw 'Ticket missing'}
            if($line.Result -eq $hash){$seen=$true}
        }until($line.Result -match '(?:sendme receive (blob[a-zA-Z0-9]+)|^ticket=(trand[12]-[A-Za-z0-9_-]+)$)')
        $ticket=$Matches[1] ?? $Matches[2]
        if($FromMac -and !$seen){$row.stage='source hash';throw 'Mac source mismatch'}
        $row.stage='connect'
        if($winFirst){
            $m=Start-Peer ssh ($sshArgs+@($cmd)) $work
            $me=$m.StandardError.ReadToEndAsync()
            $m.StandardInput.Write($ticket+"`n")
            $m.StandardInput.Close()
        }else{
            if($FromMac){
                $params=@('receive',$ticket)+$opts
                $params+=if($isTrand){@('--out',"$work/$name")}else{@('-v')}
            }else{$params=@('send',$src,'--to',$ticket)+$opts}
            $w=Start-Peer $exe $params $work
            $we=$w.StandardError.ReadToEndAsync()
        }
        $wo=$w.StandardOutput.ReadToEndAsync()
        $mo=$m.StandardOutput.ReadToEndAsync()
        $clock.Restart()
        $active=if($winFirst){$m}else{$w}
        while(!$active.HasExited){
            if($clock.Elapsed.TotalSeconds -gt 300){$row.stage='timeout';throw 'Peer timeout'}
            $w.Refresh()
            if(!$w.HasExited){$row.win_peak=[math]::Max($row.win_peak,$w.PeakWorkingSet64)}
            $null=$active.WaitForExit(15)
        }
        $winMs=$clock.Elapsed.TotalMilliseconds
        if($winFirst){
            if(!$w.HasExited){$w.Kill()}
            $w.WaitForExit()
        }elseif(!$isTrand){
            $m.StandardInput.Close()
        }
        if(!$m.WaitForExit(15000)){throw 'Mac peer timeout'}
        $winLog=$wo.Result+"`n"+$we.Result
        $macLog=$mo.Result+"`n"+$me.Result
        $row.mac_rss=Get-Field $macLog '(\d+)\s+maximum resident'
        if($FromMac){
            $ms=($w.ExitTime-$w.StartTime).TotalMilliseconds
            $row.receiver_ms=if($ms -gt 0 -and $ms -lt 310000){$ms}else{$winMs}
        }else{$row.receiver_ms=1000*[double](Get-Field $macLog '([\d.]+) real')}
        foreach($side in 'win','mac'){
            $log=if($side -eq 'win'){$winLog}else{$macLog}
            foreach($key in 'bind_ms','handshake_ms','data_ms','save_ms','confirm_ms','shutdown_ms','cli_ms'){
                $row["${side}_$key"]=Get-Field $log "\b$key=([\d.]+)"
            }
        }
        if($m.ExitCode -or (!$winFirst -and $w.ExitCode)){
            $row.stage=switch -Regex ("$winLog $macLog"){
                'cannot bind|binding timed out' {'bind'; break}
                'handshake timed out|cannot connect' {'handshake'; break}
                'confirmation|confirm save' {'confirm'; break}
                'timed out' {'peer timeout'; break}
                default {'peer exit'}
            }
            throw 'Peer failure'
        }
        $row.stage='integrity'
        if($FromMac){
            if((Get-Item -LiteralPath "$work/$name").Length -ne $Size -or (Get-HashValue "$work/$name") -ne $hash){throw 'Windows hash mismatch'}
        }elseif(($mo.Result -split '\s+') -notcontains $hash -or ($mo.Result -split '\s+') -notcontains "bytes=$Size"){throw 'Mac hash mismatch'}
        $row.digest=$hash
        if($isTrand){
            $row.stage='path'
            if(!$winLog.Contains('path=direct') -or !$macLog.Contains('path=direct')){throw 'Path not direct'}
            $row.path='direct'
        }elseif("$winLog $macLog" -match 'connected directly'){$row.path='direct'}
        if($row.receiver_ms -gt 0){$row.mib_s=[math]::Round($Size/1MB*1000/$row.receiver_ms,3)}
        $row.status='ok'
        $row.stage='complete'
    }catch{
        # Peer output can contain one-time credentials. Store only structured metrics.
        Write-Warning "$id failed at $($row.stage) (line $($_.InvocationInfo.ScriptLineNumber))"
    }finally{
        foreach($peer in $w,$m){
            if($peer){
                $peer.StandardInput.Close()
                if(!$peer.WaitForExit(1500)){$peer.Kill()}
                $peer.Dispose()
            }
        }
    }
    [pscustomobject]$row
}
Write-Host "Run $run $Network Windows=$WindowsTun Mac=$MacTun"
$versions=& ssh @sshArgs ($prefix+'trand --version && sendme --version && b3sum --version')
if($LASTEXITCODE){throw 'SSH preflight failed'}
$localVersions=@(& "$root/target/release/trand.exe" --version; & "$bench/tools/sendme.exe" --version; & "$bench/tools/b3sum.exe" --version)
if(($versions -join ',') -ne ($localVersions -join ',') -or $versions -notcontains 'sendme 0.37.2'){throw 'Tool version mismatch'}
$versions | Set-Content "$dir/versions.txt"
foreach($round in 1..$Rounds){
    foreach($fromMac in $false,$true){
        foreach($size in $Sizes){
            foreach($tool in $Tools){
                if($CheckState){& $CheckState}
                $row=Invoke-Pair $tool $size $fromMac $round
                $row | ConvertTo-Json -Compress | Add-Content "$dir/results.jsonl"
                Write-Host "$round $tool $($row.from) $size $($row.stage) $($row.mib_s) MiB/s"
                if($CheckState){& $CheckState}
            }
        }
    }
}
