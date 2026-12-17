# p11k shell layer: a login pwsh has already loaded its profile; only a non-login one needs the
# template to source it.
if (-not $env:P11K_LOGIN) {
    $P11kProfile = if ($env:P11K_USER_RC) { $env:P11K_USER_RC } else { $PROFILE }
    if ($P11kProfile -and (Test-Path -LiteralPath $P11kProfile -PathType Leaf)) {
        . $P11kProfile
    }
}

if (-not (Test-Path variable:global:P11kGen)) { $global:P11kGen = 0 }

function prompt {
    Remove-Item Env:P11K_ENGINE -ErrorAction SilentlyContinue
    [Environment]::CurrentDirectory = $PWD.Path
    $P11kAck = $env:P11K_ACK
    $global:P11kGen = [int]$global:P11kGen + 1
    if ([IO.File]::Exists($P11kAck)) { [IO.File]::Delete($P11kAck) }
    [IO.File]::AppendAllText($env:P11K_ANNOUNCE, "h`t$($global:P11kGen)`n")
    $P11kWait = 0
    $P11kAcked = $false
    $P11kRows = 0
    $P11kInput = 0
    $P11kLeft = '❯ '
    while ($P11kWait -lt 400) {
        if ([IO.File]::Exists($P11kAck)) {
            $P11kAckLines = @(Get-Content -LiteralPath $P11kAck)
            if ($P11kAckLines.Length -ge 7 -and ([string]$P11kAckLines[6]) -eq ([string]$global:P11kGen)) {
                [IO.File]::Delete($P11kAck)
                $P11kAcked = $true
                if ($P11kAckLines.Length -ge 1) { $P11kRows = [int]$P11kAckLines[0] }
                if ($P11kAckLines.Length -ge 3) { $P11kInput = [int]$P11kAckLines[2] }
                if ($P11kInput -eq 1 -and $P11kAckLines.Length -ge 4) {
                    $P11kLeft = [string]$P11kAckLines[3]
                }
                break
            }
        }
        Start-Sleep -Milliseconds 5
        $P11kWait++
    }
    $P11kLead = "`n" * $P11kRows
    $P11kSignal = if ($P11kAcked) { "`e]1337;p11k;p;$($global:P11kGen)`a" } else { '' }
    "$P11kLead$P11kSignal$P11kLeft"
}
