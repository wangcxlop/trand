#requires -Version 7.2
# Run at the Windows console. This script never changes networking or firewall settings.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ipaddress]$WindowsIP,
    [Parameter(Mandatory)][ipaddress]$MacIP,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$')][string]$MacUser,
    [ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$')][string]$MacRepo='trand',
    [scriptblock]$CheckTun,
    [switch]$PreflightOnly
)
$ErrorActionPreference='Stop'
$base=Join-Path (Split-Path $PSScriptRoot) 'target/bench'
$monitorFile=Join-Path $base ("uplink-"+[guid]::NewGuid().ToString('N')+'.csv')
$monitor=Start-Job -ArgumentList $MacUser,"$MacIP",$base,$monitorFile -ScriptBlock {
    param($user,$mac,$folder,$log)
    $ErrorActionPreference='Stop'
    $options=@('-o',"UserKnownHostsFile=$folder/mac_known_hosts",'-o','StrictHostKeyChecking=yes',
        '-o','BatchMode=yes','-o','ConnectTimeout=4','-o','ServerAliveInterval=4','-o','ServerAliveCountMax=2',"$user@$mac")
    # Pin a reachable IPv4 separately on each host so a DNS outage cannot pass as offline.
    # Keep TLS name verification on. A redirect or an HTTP error still proves connectivity.
    $macAddr=ssh @options 'curl -q -I -4 --noproxy "*" --max-time 8 -s -o /dev/null -w "%{remote_ip}" https://www.apple.com/'
    $winAddr=curl.exe -q -I -4 --noproxy '*' --max-time 8 -s -o NUL -w '%{remote_ip}' https://www.apple.com/
    foreach($address in $macAddr,$winAddr){
        if($address -notmatch '^\d{1,3}(\.\d{1,3}){3}$' -or $address -match '^(127\.|198\.1[89]\.)'){
            throw 'No direct IPv4 for control probe'
        }
    }
    $probe='for url in https://crates.io/ https://www.apple.com/; do curl -q -I --resolve www.apple.com:443:'+$macAddr+' --noproxy "*" --max-time 4 -s -o /dev/null -w "%{http_code}\n" "$url"; done; echo lan'
    while($true) {
        $remote=ssh @options $probe
        $lan=$LASTEXITCODE -eq 0 -and $remote.Count -eq 3 -and $remote[2] -eq 'lan'
        $local=foreach($url in 'https://crates.io/','https://www.apple.com/'){
            curl.exe -q -I --resolve "www.apple.com:443:$winAddr" --noproxy '*' --max-time 4 -s -o NUL -w '%{http_code}' $url
        }
        $state=if(!$lan -or $local.Count -ne 2){'unknown'}
            elseif($local[0] -eq '000' -and $local[1] -eq '000' -and $remote[0] -eq '000' -and $remote[1] -eq '000'){'offline'}
            elseif(($local -match '^[1-5]\d\d$') -and ($remote -match '^[1-5]\d\d$')){'online'}
            else{'partial'}
        [pscustomobject]@{utc=[DateTime]::UtcNow.ToString('o');state=$state;windows=$local -join '/';mac=if($lan){$remote[0..1] -join '/'}else{'no SSH'}} |
            Export-Csv -Append -Path $log
        Start-Sleep 2
    }
}
function Read-Uplink {
    if($monitor.State -ne 'Running'){throw 'Uplink monitor stopped'}
    if(Test-Path -LiteralPath $monitorFile){Import-Csv $monitorFile}
}
function Wait-Uplink($State,$Count,$Seconds){
    $deadline=[datetime]::UtcNow.AddSeconds($Seconds)
    do {
        $recent=@(Read-Uplink | Select-Object -Last $Count)
        if($recent.Count -eq $Count -and !($recent | Where-Object state -ne $State)){return}
        Start-Sleep 2
    }while([datetime]::UtcNow -lt $deadline)
    throw "Timed out waiting for $State on both machines"
}
function Confirm-Offline {
    $samples=@(Read-Uplink)
    if(!$samples.Count -or ($samples | Select-Object -Skip $startIndex | Where-Object state -ne 'offline') -or
        [datetime]::UtcNow.Subtract([datetime]::Parse($samples[-1].utc).ToUniversalTime()).TotalSeconds -gt 40){
        throw 'Offline condition lost. Discard the run.'
    }
    if($CheckTun){& $CheckTun}
}
try {
    Write-Host "Monitoring $monitorFile"
    if($CheckTun){& $CheckTun}
    Wait-Uplink online 2 60
    Write-Host '已确认两端外网可达，SSH 正常。'
    if($PreflightOnly){return}
    Write-Host '现在请断开路由器外网，保持 Wi-Fi 和局域网。检测到断网后会自动开始。' -ForegroundColor Yellow
    Wait-Uplink offline 2 300
    $startIndex=@(Read-Uplink).Count-2
    Write-Host '两端外网探测均失败，局域网 SSH 仍可用。开始双机测试。'
    & "$PSScriptRoot/bench-pair.ps1" -WindowsIP $WindowsIP -MacIP $MacIP -MacUser $MacUser -MacRepo $MacRepo `
        -WindowsTun off -MacTun off -Network offline -CheckState ${function:Confirm-Offline}
    $last=@(Read-Uplink).Count
    $limit=[datetime]::UtcNow.AddSeconds(45)
    while(@(Read-Uplink).Count -le $last -and [datetime]::UtcNow -lt $limit){Start-Sleep 1}
    if(@(Read-Uplink).Count -le $last){throw 'Missing final offline sample'}
    Confirm-Offline
    Write-Host '离线条件校验完成。' -ForegroundColor Green
} finally {
    if(!$PreflightOnly){
        Write-Host '请立即恢复路由器外网。' -ForegroundColor Yellow
        try {Wait-Uplink online 2 240; Write-Host '两端外网已恢复。'} catch {Write-Warning '请在本机检查联网状态。'}
    }
    Stop-Job $monitor
    Remove-Job $monitor
}
