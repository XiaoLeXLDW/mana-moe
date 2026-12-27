$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\package-common.ps1"

Invoke-RustPackage 'mana-moe-relay' 'mana-moe-relay-{0}-linux-x64' {
    param($path)
    $built = Join-Path $env:CARGO_TARGET_DIR 'x86_64-unknown-linux-musl\release\mana-moe-relay'
    Copy-Item -LiteralPath $built -Destination $path
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne
        (Get-FileHash -LiteralPath $built -Algorithm SHA256).Hash) {
        throw 'Relay binary mismatch'
    }
}
