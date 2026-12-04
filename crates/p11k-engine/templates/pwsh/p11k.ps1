# p11k shell layer: a login pwsh has already loaded its profile; only a non-login one needs the
# template to source it.
if (-not $env:P11K_LOGIN) {
    $P11kProfile = if ($env:P11K_USER_RC) { $env:P11K_USER_RC } else { $PROFILE }
    if ($P11kProfile -and (Test-Path -LiteralPath $P11kProfile -PathType Leaf)) {
        . $P11kProfile
    }
}

function prompt {
    Remove-Item Env:P11K_ENGINE -ErrorAction SilentlyContinue
    [Environment]::CurrentDirectory = $PWD.Path
    "`n❯ `e]1337;p11k;p`a"
}
