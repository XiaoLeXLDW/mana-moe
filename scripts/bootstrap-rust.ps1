$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\env-rust.ps1"
if (!(Test-Path $env:CC_x86_64_pc_windows_gnullvm) -or !(Test-Path $env:AR_x86_64_pc_windows_gnullvm)) {
    $zip = 'llvm-mingw-20260826-ucrt-x86_64.zip'
    curl.exe -fSL --retry 3 "https://github.com/mstorsjo/llvm-mingw/releases/download/20260826/$zip" -o "$manaTools\$zip"
    if ($LASTEXITCODE) { throw 'LLVM download failed' }
    if ((Get-FileHash "$manaTools\$zip").Hash -ne 'ae601f4e0f72bbdf441ad2df8bb16f037e2e9251559ea6b37b4057aef39c06c3') {
        throw 'LLVM checksum mismatch'
    }
    Expand-Archive -LiteralPath "$manaTools\$zip" -DestinationPath $manaTools -Force
}
$rustup = "$env:CARGO_HOME\bin\rustup.exe"
if (!(Test-Path $rustup)) {
    $init = "$manaTools\rustup-init.exe"
    $url = 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe'
    $expected = curl.exe -fsSL --retry 3 "$url.sha256"
    if ($LASTEXITCODE -or $expected -isnot [string] -or $expected -notmatch '^([0-9a-f]{64})(?:\s|$)') {
        throw 'Cannot obtain rustup checksum'
    }
    $digest = $Matches[1]
    if (![IO.File]::Exists($init) -or (Get-FileHash -LiteralPath $init -Algorithm SHA256).Hash -ne $digest) {
        $temp = "$init.$([guid]::NewGuid().ToString('N')).part"
        try {
            curl.exe -fSL --retry 3 $url -o $temp
            if ($LASTEXITCODE) { throw 'rustup download failed' }
            if ((Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash -ne $digest) {
                throw 'rustup checksum mismatch'
            }
            if ([IO.File]::Exists($init)) {
                [IO.File]::Replace($temp, $init, [NullString]::Value)
            } else {
                [IO.File]::Move($temp, $init)
            }
        } finally {
            [IO.File]::Delete($temp)
        }
    }
    # Hosted Windows runners already have a separate system Rust installation.
    $previousCheck = $env:RUSTUP_INIT_SKIP_PATH_CHECK
    try {
        $env:RUSTUP_INIT_SKIP_PATH_CHECK = 'yes'
        & $init -y --no-modify-path --default-host x86_64-pc-windows-gnullvm --default-toolchain none --profile minimal
        if ($LASTEXITCODE) { throw 'rustup installation failed' }
    } finally {
        $env:RUSTUP_INIT_SKIP_PATH_CHECK = $previousCheck
    }
}
$bin = "$env:RUSTUP_HOME\toolchains\$env:RUSTUP_TOOLCHAIN\bin"
if (@('cargo','rustc','rustfmt','cargo-clippy') | Where-Object { !(Test-Path "$bin\$_.exe") }) {
    & $rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --component rustfmt,clippy --no-self-update
    if ($LASTEXITCODE) { throw 'Rust toolchain installation failed' }
}
cargo --version
if ($LASTEXITCODE) { throw 'Cargo is unavailable' }
