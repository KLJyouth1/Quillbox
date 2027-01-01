# qb-meta: {"id": "script-check-ports", "kind": "script", "status": "active", "tags": ["ports", "ops", "healthcheck"]}
# TCP port reachability checker for BlueBay fictional platform services.
# Default checked ports: 18080, 18081, 16379, 19443, 19090.
#   18080 = quill-gateway HTTP service
#   18081 = quill-gateway admin health port
#   16379 = nebula-cache proxy port
#   19443 = tide-pay gRPC port
#   19090 = coral-auth HTTP port
# Usage: powershell -NoProfile -File scripts/check_ports.ps1 -Ports 18080,16379 -AsJson
# Exit code: 0 when every target port is reachable; 1 when at least one port fails.

[CmdletBinding()]
param(
    [int[]]$Ports = @(18080, 18081, 16379, 19443, 19090),
    [string]$TargetHost = "127.0.0.1",
    [int]$TimeoutMs = 1000,
    [switch]$AsJson
)

$ErrorActionPreference = "Continue"
$results = @()

foreach ($port in $Ports) {
    $client = New-Object System.Net.Sockets.TcpClient
    $listening = $false
    try {
        $async = $client.BeginConnect($TargetHost, $port, $null, $null)
        if ($async.AsyncWaitHandle.WaitOne($TimeoutMs, $false)) {
            try {
                $client.EndConnect($async)
                $listening = $client.Connected
            } catch {
                $listening = $false
            }
        }
    } catch {
        $listening = $false
    } finally {
        $client.Close()
    }

    $results += [pscustomobject]@{
        host      = $TargetHost
        port      = $port
        listening = $listening
        timeoutMs = $TimeoutMs
    }
}

$allOk = ($results | Where-Object { -not $_.listening }).Count -eq 0

if ($AsJson) {
    [pscustomobject]@{
        ok        = $allOk
        targetHost = $TargetHost
        results   = $results
    } | ConvertTo-Json -Depth 4
} else {
    $results | Format-Table -AutoSize | Out-String | Write-Output
}

if ($allOk) { exit 0 } else { exit 1 }
