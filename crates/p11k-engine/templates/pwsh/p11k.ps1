# p11k shell layer: a login pwsh has already loaded its profile; only a non-login one needs the
# template to source it.
if (-not $env:P11K_LOGIN) {
    $P11kProfile = if ($env:P11K_USER_RC) { $env:P11K_USER_RC } else { $PROFILE }
    if ($P11kProfile -and (Test-Path -LiteralPath $P11kProfile -PathType Leaf)) {
        . $P11kProfile
    }
}

if (-not (Test-Path variable:global:P11kGen)) { $global:P11kGen = 0 }
if (-not (Test-Path variable:global:P11kRedraw)) { $global:P11kRedraw = $false }
if (-not (Test-Path variable:global:P11kLastRows)) { $global:P11kLastRows = 0 }
if (-not (Test-Path variable:global:P11kFold)) { $global:P11kFold = $false }
if (-not (Test-Path variable:global:P11kTransientPrompt)) { $global:P11kTransientPrompt = '' }
if (-not (Test-Path variable:global:P11kTransient)) { $global:P11kTransient = $false }

function prompt {
    if ($global:P11kTransient) {
        $global:P11kTransient = $false
        return $global:P11kTransientPrompt
    }
    Remove-Item Env:P11K_ENGINE -ErrorAction SilentlyContinue
    [Environment]::CurrentDirectory = $PWD.Path
    $P11kRedraw = $global:P11kRedraw
    $global:P11kRedraw = $false
    $P11kAck = $env:P11K_ACK
    $global:P11kGen = [int]$global:P11kGen + 1
    if ([IO.File]::Exists($P11kAck)) { [IO.File]::Delete($P11kAck) }
    [IO.File]::AppendAllText($env:P11K_ANNOUNCE, "h`t$($global:P11kGen)`n")
    $P11kWait = 0
    $P11kAcked = $false
    $P11kRows = 0
    $P11kInput = 0
    $P11kLeft = '❯ '
    $global:P11kFold = $false
    $global:P11kTransientPrompt = ''
    while ($P11kWait -lt 400) {
        if ([IO.File]::Exists($P11kAck)) {
            $P11kAckLines = @(Get-Content -LiteralPath $P11kAck)
            if ($P11kAckLines.Length -ge 8 -and ([string]$P11kAckLines[6]) -eq ([string]$global:P11kGen)) {
                [IO.File]::Delete($P11kAck)
                $P11kAcked = $true
                if ($P11kAckLines.Length -ge 1) { $P11kRows = [int]$P11kAckLines[0] }
                if ($P11kAckLines.Length -ge 3) { $P11kInput = [int]$P11kAckLines[2] }
                if ($P11kInput -eq 1 -and $P11kAckLines.Length -ge 4) {
                    $P11kLeft = [string]$P11kAckLines[3]
                }
                $global:P11kFold = ([string]$P11kAckLines[1]) -eq '1'
                $global:P11kTransientPrompt = [string]$P11kAckLines[7]
                break
            }
        }
        Start-Sleep -Milliseconds 5
        $P11kWait++
    }
    # A redraw keeps the rows already on screen and only prints rows a taller terminal added.
    # Without the extra rows a new header that needs more rows than the old prompt occupied would
    # cover the line above it, which can be command output.
    $P11kLastRows = [int]$global:P11kLastRows
    $P11kLeadRows = if ($P11kRedraw) { [Math]::Max(0, $P11kRows - $P11kLastRows) } else { $P11kRows }
    if ($P11kAcked) { $global:P11kLastRows = $P11kRows }
    $P11kLead = "`n" * $P11kLeadRows
    $P11kSignal = if ($P11kAcked) { "`e]1337;p11k;p;$($global:P11kGen)`a" } else { '' }
    if (Get-Command Set-PSReadLineOption -ErrorAction SilentlyContinue) {
        # InvokePrompt blanks ExtraPromptLineCount + 1 rows before calling this prompt. A
        # transient fold must clear the header rows; normal typing and F12 must not.
        $P11kExtraRows = if ($P11kAcked -and $global:P11kFold) { [int]$P11kRows } else { 0 }
        Set-PSReadLineOption -ExtraPromptLineCount $P11kExtraRows
    }
    "$P11kLead$P11kSignal$P11kLeft"
}

# PSReadLine has no resize event. The engine sends F12 after a resize at the prompt. The handler
# marks the prompt invocation as a redraw, so the prompt function keeps the rows already on screen
# and prints only rows a taller terminal added; the engine paints the new header over the old one
# in place, and InvokePrompt redraws the current input without submitting it.
if (Get-Command Set-PSReadLineKeyHandler -ErrorAction SilentlyContinue) {
    # A submitted command can fold the prompt to the transient string from the ack. PSReadLine
    # has no transient hook, so the Enter handler re-runs the prompt through InvokePrompt before
    # accepting the line. Incomplete commands keep their full prompt.
    Set-PSReadLineKeyHandler -Key Enter -BriefDescription 'P11kTransientEnter' -ScriptBlock {
        $parseErrors = $null
        [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$null, [ref]$null, [ref]$parseErrors, [ref]$null)
        $executingCommand = $parseErrors.Count -eq 0
        try {
            if ($executingCommand -and $global:P11kFold -and $global:P11kTransientPrompt) {
                $global:P11kTransient = $true
                [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt()
            }
        } finally {
            [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
        }
    }
    Set-PSReadLineKeyHandler -Chord 'F12' -ScriptBlock {
        $global:P11kRedraw = $true
        # Without the Y argument InvokePrompt uses PSReadLine's cached initial row, which is
        # stale after a resize reflowed the screen. Redraw on the physical cursor row instead.
        [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt($null, [Console]::CursorTop)
    }
}
