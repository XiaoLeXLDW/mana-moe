$manaRoot = Split-Path -Parent $PSScriptRoot
$manaTools = Join-Path $manaRoot '.tools'
$env:CARGO_HOME = Join-Path $manaTools 'cargo'
$env:RUSTUP_HOME = Join-Path $manaTools 'rustup'
$env:CARGO_TARGET_DIR = Join-Path $manaRoot 'server\target'
$manaChannel = (Select-String -Path "$manaRoot\server\rust-toolchain.toml" -Pattern '^channel = "(.+)"').Matches[0].Groups[1].Value
$env:RUSTUP_TOOLCHAIN = "$manaChannel-x86_64-pc-windows-gnullvm"
$env:TEMP = $env:TMP = $env:TMPDIR = Join-Path $manaTools 'rust-temp'
[IO.Directory]::CreateDirectory($env:TEMP) | Out-Null
$manaLlvm = Join-Path $manaTools 'llvm-mingw-20260826-ucrt-x86_64\bin'
$env:CC_x86_64_pc_windows_gnullvm = "$manaLlvm\x86_64-w64-mingw32-clang.exe"
$env:AR_x86_64_pc_windows_gnullvm = "$manaLlvm\llvm-ar.exe"
$manaBins = @("$env:CARGO_HOME\bin", $manaLlvm)
$env:PATH = ($manaBins + @($env:PATH -split ';' | Where-Object { $_ -and $_ -notin $manaBins })) -join ';'

# Strip local machine paths from compiled Rust binaries (rustc evaluates mappings in reverse order, so general prefixes come first).
$manaRemapPairs = [Collections.Generic.List[string]]::new()
foreach ($pair in @(
    @($env:USERPROFILE, '/user'),
    @($manaRoot, '/workspace'),
    @($manaTools, '/tools'),
    @($env:CARGO_HOME, '/cargo'),
    @($env:RUSTUP_HOME, '/rustup')
)) {
    $src = $pair[0]
    $dst = $pair[1]
    if ([string]::IsNullOrWhiteSpace($src)) { continue }
    $norm = $src.TrimEnd('\', '/')
    $variants = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($candidate in @(
        $norm,
        ($norm -replace '\\', '/'),
        $(if ($norm -match '^[A-Za-z]:') { $norm.Substring(0, 1).ToLowerInvariant() + $norm.Substring(1) } else { $norm }),
        $(if ($norm -match '^[A-Za-z]:') { ($norm.Substring(0, 1).ToLowerInvariant() + $norm.Substring(1)) -replace '\\', '/' } else { $norm }),
        $(if ($norm -match '^[A-Za-z]:') { $norm.Substring(0, 1).ToUpperInvariant() + $norm.Substring(1) } else { $norm }),
        $(if ($norm -match '^[A-Za-z]:') { ($norm.Substring(0, 1).ToUpperInvariant() + $norm.Substring(1)) -replace '\\', '/' } else { $norm })
    )) {
        if ($variants.Add($candidate)) {
            $manaRemapPairs.Add("--remap-path-prefix=$candidate=$dst")
        }
    }
}
$env:CARGO_ENCODED_RUSTFLAGS = $manaRemapPairs -join [char]0x1f

# Windows cargo check for the Linux relay. Let a configured musl toolchain take priority.
if (!$env:CC_x86_64_unknown_linux_musl -and !$env:CFLAGS_x86_64_unknown_linux_musl -and
    !(Get-Command x86_64-linux-musl-gcc -ErrorAction SilentlyContinue)) {
    $env:CC_x86_64_unknown_linux_musl = "$manaLlvm\clang.exe"
    $env:AR_x86_64_unknown_linux_musl = "$manaLlvm\llvm-ar.exe"
    # ring's C sources can compile without a Linux sysroot in freestanding mode.
    $env:CFLAGS_x86_64_unknown_linux_musl = '--target=x86_64-unknown-linux-musl -ffreestanding -nostdlibinc -DRING_CORE_NOSTDLIBINC=1'
}
