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
if (-not (Test-Path variable:global:P11kCmdStarted)) { $global:P11kCmdStarted = $false }
if (-not (Test-Path variable:global:P11kMarkers)) { $global:P11kMarkers = $false }
if (-not (Test-Path variable:global:P11kPromptText)) { $global:P11kPromptText = '' }
if (-not (Test-Path variable:global:P11kNonce)) { $global:P11kNonce = '' }
if (-not (Test-Path variable:global:P11kEnvVars)) { $global:P11kEnvVars = @() }
$global:P11kOsc = if ($env:P11K_OSC -eq '633') { '633' } else { '133' }
Remove-Item Env:P11K_OSC -ErrorAction SilentlyContinue
Remove-Item Env:VSCODE_INJECTION -ErrorAction SilentlyContinue
if ($env:VSCODE_NONCE) { $global:P11kNonce = [string]$env:VSCODE_NONCE }
Remove-Item Env:VSCODE_NONCE -ErrorAction SilentlyContinue
if ($global:P11kOsc -eq '633' -and $env:VSCODE_SHELL_ENV_REPORTING) {
    foreach ($P11kName in ([string]$env:VSCODE_SHELL_ENV_REPORTING -split ',')) {
        if ($P11kName -match '^[A-Za-z_][A-Za-z0-9_]*$') {
            $global:P11kEnvVars += $P11kName
        }
    }
}
Remove-Item Env:VSCODE_SHELL_ENV_REPORTING -ErrorAction SilentlyContinue
if ($global:P11kOsc -eq '633') {
    $global:P11kMarkA = "`e]633;A`a"
    $global:P11kMarkB = "`e]633;B`a"
    $global:P11kMarkC = "`e]633;C`a"
    $global:P11kMarkD = "`e]633;D;"
    $global:P11kMarkE = "`e]633;E;"
    $global:P11kMarkP = "`e]633;P;Cwd="
    $global:P11kMarkRich = "`e]633;P;HasRichCommandDetection=True`a"
    $global:P11kMarkIsWindows = "`e]633;P;IsWindows=False`a"
    $global:P11kMarkPrompt = "`e]633;P;Prompt="
    $global:P11kMarkCont = "`e]633;P;ContinuationPrompt="
} else {
    $global:P11kMarkA = "`e]133;A`a"
    $global:P11kMarkB = "`e]133;B`a"
    $global:P11kMarkC = "`e]133;C`a"
    $global:P11kMarkD = "`e]133;D;"
}

# OSC 633 E/P values escape backslash, semicolon and control bytes as \, \x3b and \xHH.
function _P11kEscape633([string]$Value) {
    $out = [System.Text.StringBuilder]::new()
    foreach ($ch in $Value.ToCharArray()) {
        $code = [int]$ch
        if ($ch -eq '\') {
            [void]$out.Append('\\')
        } elseif ($ch -eq ';') {
            [void]$out.Append('\x3b')
        } elseif ($code -lt 32 -or $code -eq 127) {
            [void]$out.Append(('\x{0:x2}' -f $code))
        } else {
            [void]$out.Append($ch)
        }
    }
    $out.ToString()
}

function _P11kWriteProps {
    if ($global:P11kOsc -ne '633') { return }
    [Console]::Out.Write($global:P11kMarkRich)
    $cwd = _P11kEscape633 $PWD.Path
    if ($global:P11kNonce) {
        [Console]::Out.Write("$global:P11kMarkP$cwd;$($global:P11kNonce)`a")
    } else {
        [Console]::Out.Write("$global:P11kMarkP$cwd`a")
    }
    if ($global:P11kPromptText) {
        [Console]::Out.Write("$global:P11kMarkPrompt$(_P11kEscape633 $global:P11kPromptText)`a")
    }
    if (Get-Command Get-PSReadLineOption -ErrorAction SilentlyContinue) {
        $continuation = (Get-PSReadLineOption).ContinuationPrompt
        if ($continuation) {
            [Console]::Out.Write("$global:P11kMarkCont$(_P11kEscape633 ([string]$continuation))`a")
        }
    }
    [Console]::Out.Write($global:P11kMarkIsWindows)
}

# Write the shell's full exported environment for the engine's prompt-time snapshot. The
# process pipe is read as raw bytes: PowerShell text redirection would re-encode the NUL
# separators and non-UTF-8 values. The file is precreated with mode 0600 by the engine.
function _P11kWriteShellEnv {
    if (-not $env:P11K_ENV) { return }
    # Resolve env from PATH: sandboxed and Nix environments may not provide /usr/bin/env.
    $envCommand = Get-Command env -CommandType Application -ErrorAction Stop | Select-Object -First 1
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $envCommand.Source
    $startInfo.Arguments = '-0'
    $startInfo.RedirectStandardOutput = $true
    $startInfo.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::Start($startInfo)
    try {
        $buffer = [System.IO.MemoryStream]::new()
        $process.StandardOutput.BaseStream.CopyTo($buffer)
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) {
            throw "env -0 exited with code $($process.ExitCode)"
        }
        [System.IO.File]::WriteAllBytes($env:P11K_ENV, $buffer.ToArray())
    } finally {
        $process.Dispose()
    }
}

function _P11kWriteEnv {
    if ($global:P11kOsc -ne '633' -or $global:P11kEnvVars.Count -eq 0) { return }
    $start = "EnvSingleStart;1;$($global:P11kNonce)"
    $end = "EnvSingleEnd;$($global:P11kNonce)"
    [Console]::Out.Write("`e]633;$start`a")
    foreach ($name in $global:P11kEnvVars) {
        $value = [Environment]::GetEnvironmentVariable($name)
        if ($null -ne $value) {
            $escaped = _P11kEscape633 ([string]$value)
            [Console]::Out.Write("`e]633;EnvSingleEntry;$name;$escaped;$($global:P11kNonce)`a")
        }
    }
    [Console]::Out.Write("`e]633;$end`a")
}

if ($env:P11K_ANNOUNCE) {
    [IO.File]::AppendAllText($env:P11K_ANNOUNCE, "e`t1`n")
}

function prompt {
    $P11kCommandOk = $?
    if ($global:P11kTransient) {
        $global:P11kTransient = $false
        return "$global:P11kMarkA$global:P11kTransientPrompt$global:P11kMarkB"
    }
    if ($global:P11kCmdStarted) {
        $global:P11kCmdStarted = $false
        if ($global:P11kMarkers) {
            # VS Code's own prompt uses `[int]!$?`, so 0 and 1 are the two decoration states.
            # Using $LASTEXITCODE here would report a stale native exit code after a failed cmdlet.
            $P11kStatus = if ($P11kCommandOk) { 0 } else { 1 }
            [Console]::Out.Write("$global:P11kMarkD$P11kStatus`a")
        }
    }
    $global:P11kMarkers = $false
    $global:P11kPromptText = ''
    Remove-Item Env:P11K_ENGINE -ErrorAction SilentlyContinue
    [Environment]::CurrentDirectory = $PWD.Path
    $P11kRedraw = $global:P11kRedraw
    $global:P11kRedraw = $false
    $P11kAck = $env:P11K_ACK
    # Snapshot the exported shell environment before announcing the prompt. The engine reads it
    # when it handles `h`; writing it first guarantees the file belongs to this generation.
    # A failed snapshot must not stop the handshake: the engine falls back to its startup
    # environment, and the error stays visible on stderr.
    try {
        _P11kWriteShellEnv
    } catch {
        [Console]::Error.WriteLine("p11k: cannot write the environment snapshot: $($_.Exception.Message)")
    }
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
    # Allow about five seconds on a loaded machine; normal prompts leave as soon as the ack is readable.
    while ($P11kWait -lt 1000) {
        if ([IO.File]::Exists($P11kAck)) {
            $P11kAckLines = @(Get-Content -LiteralPath $P11kAck)
            if ($P11kAckLines.Length -ge 9 -and ([string]$P11kAckLines[6]) -eq ([string]$global:P11kGen)) {
                [IO.File]::Delete($P11kAck)
                $P11kAcked = $true
                $global:P11kMarkers = $true
                $global:P11kPromptText = [string]$P11kAckLines[8]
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
    if ($P11kAcked -and $global:P11kMarkers) {
        _P11kWriteProps
        _P11kWriteEnv
        [Console]::Out.Flush()
    }
    if (Get-Command Set-PSReadLineOption -ErrorAction SilentlyContinue) {
        # InvokePrompt blanks ExtraPromptLineCount + 1 rows before calling this prompt. A
        # transient fold must clear the header rows; normal typing and F12 must not.
        $P11kExtraRows = if ($P11kAcked -and $global:P11kFold) { [int]$P11kRows } else { 0 }
        Set-PSReadLineOption -ExtraPromptLineCount $P11kExtraRows
    }
    $P11kSuffix = if ($P11kAcked -and $global:P11kMarkers) { $global:P11kMarkB } else { '' }
    "$P11kLead$P11kSignal$P11kLeft$P11kSuffix"
}

# PSReadLine has no resize event. The engine sends F12 after a resize at the prompt. The handler
# marks the prompt invocation as a redraw, so the prompt function keeps the rows already on screen
# and prints only rows a taller terminal added; the engine paints the new header over the old one
# in place, and InvokePrompt redraws the current input without submitting it.
if (Get-Command Set-PSReadLineKeyHandler -ErrorAction SilentlyContinue) {
    # PSConsoleHostReadLine is the common acceptance point for Enter, Ctrl+O/AcceptAndGetNext and
    # custom AcceptLine bindings. Wrapping it emits E/C and the command-submitted event for every
    # accepted command line, not only for the Enter key.
    if (Test-Path function:PSConsoleHostReadLine) {
        $global:P11kOriginalReadLine = $function:PSConsoleHostReadLine
        function Global:PSConsoleHostReadLine {
            $P11kLine = $global:P11kOriginalReadLine.Invoke()
            if (-not [string]::IsNullOrWhiteSpace($P11kLine)) {
                # The command-submitted event drives same-dir even when a failed ack suppressed
                # the visible markers; E/C are only written when A/B were emitted for this prompt.
                [IO.File]::AppendAllText($env:P11K_ANNOUNCE, "c`t$($global:P11kGen)`n")
                if ($global:P11kMarkers) {
                    if ($global:P11kOsc -eq '633') {
                        $escaped = _P11kEscape633 ([string]$P11kLine)
                        [Console]::Out.Write("$global:P11kMarkE$escaped;$($global:P11kNonce)`a$global:P11kMarkC")
                    } else {
                        [Console]::Out.Write($global:P11kMarkC)
                    }
                    [Console]::Out.Flush()
                    $global:P11kCmdStarted = $true
                }
            }
            $P11kLine
        }
    }
    # A submitted command can fold the prompt to the transient string from the ack. PSReadLine
    # has no transient hook, so the Enter handler re-runs the prompt through InvokePrompt before
    # accepting the line. Incomplete commands keep their full prompt. Command-start markers are
    # emitted by the PSConsoleHostReadLine wrapper, after the transient prompt is on screen.
    Set-PSReadLineKeyHandler -Key Enter -BriefDescription 'P11kTransientEnter' -ScriptBlock {
        $parseErrors = $null
        $line = $null
        [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$null, [ref]$parseErrors, [ref]$null)
        $executingCommand = $parseErrors.Count -eq 0 -and -not [string]::IsNullOrWhiteSpace($line)
        try {
            if ($executingCommand -and $global:P11kMarkers -and $global:P11kFold -and $global:P11kTransientPrompt) {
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
