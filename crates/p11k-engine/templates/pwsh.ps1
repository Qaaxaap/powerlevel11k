# p11k shell layer: load the user's pwsh profile, then give the prompt to p11k.
$P11kProfile = if ($env:P11K_USER_RC) { $env:P11K_USER_RC } else { $PROFILE }
if ($P11kProfile -and (Test-Path -LiteralPath $P11kProfile -PathType Leaf)) {
    . $P11kProfile
}

function prompt { '❯ ' }
