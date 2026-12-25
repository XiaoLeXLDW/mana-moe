$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\env-rust.ps1"

$sep = [string][char]0x1f
$savedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$savedLinker = $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER
try {
    if (!(Get-Command x86_64-linux-musl-gcc -ErrorAction SilentlyContinue)) {
        $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
        $extra = @('-C', 'linker-flavor=ld.lld') -join $sep
        $env:CARGO_ENCODED_RUSTFLAGS = if ($savedFlags) { "$savedFlags$sep$extra" } else { $extra }
    }
    Push-Location "$manaRoot\server"
    try {
        & "$env:CARGO_HOME\bin\cargo.exe" build --locked --release --package mana-moe-relay --target x86_64-unknown-linux-musl
        if ($LASTEXITCODE) { throw 'Relay musl build failed' }
        $metadata = & "$env:CARGO_HOME\bin\cargo.exe" metadata --locked --format-version 1 --no-deps
        if ($LASTEXITCODE) { throw 'Cannot read relay package version' }
        $version = (($metadata | ConvertFrom-Json).packages | Where-Object name -eq 'mana-moe-relay').version
        if (!$version) { throw 'Missing mana-moe-relay package version' }
    } finally {
        Pop-Location
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $savedFlags
    $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = $savedLinker
}

$dist = [IO.Directory]::CreateDirectory("$manaRoot\dist")
$name = "mana-moe-relay-$version-linux-x64"
$path = Join-Path $dist.FullName $name
$built = Join-Path $env:CARGO_TARGET_DIR 'x86_64-unknown-linux-musl\release\mana-moe-relay'
if (-not (Test-Path -LiteralPath $built)) { throw "Relay binary not found: $built" }
Copy-Item -LiteralPath $built -Destination $path -Force

& "$PSScriptRoot\verify-repository.ps1" -SkipGitIndex -ArtifactPaths @($path)

$hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$path.sha256" -Encoding Ascii -Value "$hash  $name"
Write-Output "$path ($((Get-Item -LiteralPath $path).Length) bytes)"
Write-Output "SHA-256 $hash"
