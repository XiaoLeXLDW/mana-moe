function Publish-Package([string]$Path, [scriptblock]$WriteArtifact) {
    $name = [IO.Path]::GetFileName($Path)
    $stage = Join-Path ([IO.Path]::GetDirectoryName($Path)) ([IO.Path]::GetRandomFileName())
    $temp = Join-Path $stage $name
    $backup = Join-Path $stage 'previous'
    $cleanup = $true
    [void][IO.Directory]::CreateDirectory($stage)
    try {
        & $WriteArtifact $temp
        $size = (Get-Item -LiteralPath $temp).Length
        if (!$size) { throw "Empty artifact: $name" }
        & "$PSScriptRoot\verify-repository.ps1" -SkipGitIndex -ArtifactPaths @($temp)
        $hash = (Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash.ToLowerInvariant()
        Set-Content -LiteralPath "$temp.sha256" -Encoding Ascii -Value "$hash  $name"

        # Serialize publishers. Withdraw the old checksum before changing the bytes it describes.
        $lock = [IO.FileStream]::new("$Path.lock", [IO.FileMode]::CreateNew, [IO.FileAccess]::Write,
            [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
        try {
            if ([IO.File]::Exists("$Path.sha256")) {
                [IO.File]::Move("$Path.sha256", "$backup.sha256")
            }
            $installed = $false
            try {
                if ([IO.File]::Exists($Path)) {
                    [IO.File]::Replace($temp, $Path, $backup)
                } else {
                    [IO.File]::Move($temp, $Path)
                }
                $installed = $true
                [IO.File]::Move("$temp.sha256", "$Path.sha256")
            } catch {
                # Keep recovery files if the filesystem also refuses rollback.
                $cleanup = $false
                if ([IO.File]::Exists($backup)) {
                    if ([IO.File]::Exists($Path)) {
                        [IO.File]::Replace($backup, $Path, [NullString]::Value)
                    } else {
                        [IO.File]::Move($backup, $Path)
                    }
                } elseif ($installed) {
                    [IO.File]::Move($Path, $temp)
                }
                if ([IO.File]::Exists("$backup.sha256")) {
                    [IO.File]::Move("$backup.sha256", "$Path.sha256")
                }
                $cleanup = $true
                throw
            }
        } finally {
            $lock.Dispose()
        }
        Write-Output "$Path ($size bytes)"
        Write-Output "SHA-256 $hash"
    } finally {
        if ($cleanup) {
            foreach ($file in @($temp, "$temp.sha256", $backup, "$backup.sha256")) {
                [IO.File]::Delete($file)
            }
            [IO.Directory]::Delete($stage)
        } else {
            Write-Warning "Rollback failed. Recovery files retained in $stage"
        }
    }
}

function Invoke-RustPackage([string]$Package, [string]$NamePattern, [scriptblock]$WriteArtifact) {
    $names = @(
        'PATH', 'TEMP', 'TMP', 'TMPDIR', 'CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR',
        'RUSTUP_TOOLCHAIN', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER',
        'CC_x86_64_pc_windows_gnullvm', 'AR_x86_64_pc_windows_gnullvm',
        'CC_x86_64_unknown_linux_musl', 'AR_x86_64_unknown_linux_musl', 'CFLAGS_x86_64_unknown_linux_musl'
    )
    $previous = @{}
    foreach ($name in $names) { $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
    try {
        . "$PSScriptRoot\env-rust.ps1"
        $targetArgs = @()
        if ($Package -eq 'mana-moe-relay') {
            $targetArgs = @('--target', 'x86_64-unknown-linux-musl')
            if (!(Get-Command x86_64-linux-musl-gcc -ErrorAction SilentlyContinue)) {
                $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
                $env:CARGO_ENCODED_RUSTFLAGS = @($env:CARGO_ENCODED_RUSTFLAGS, '-C', 'linker-flavor=ld.lld') -join [char]0x1f
            }
        }
        Push-Location -LiteralPath "$manaRoot\server"
        try {
            & "$env:CARGO_HOME\bin\cargo.exe" build --locked --release --package $Package @targetArgs
            if ($LASTEXITCODE) { throw "$Package build failed" }
            $metadata = & "$env:CARGO_HOME\bin\cargo.exe" metadata --locked --format-version 1 --no-deps
            if ($LASTEXITCODE) { throw "Cannot read $Package version" }
            $version = (($metadata | ConvertFrom-Json).packages | Where-Object name -eq $Package).version
            if (!$version) { throw "Missing $Package version" }
        } finally {
            Pop-Location
        }
        $dist = [IO.Directory]::CreateDirectory("$manaRoot\dist")
        Publish-Package (Join-Path $dist.FullName ($NamePattern -f $version)) $WriteArtifact
    } finally {
        foreach ($name in $names) {
            $value = $previous[$name]
            if ($null -eq $value) { $value = [NullString]::Value }
            [Environment]::SetEnvironmentVariable($name, $value, 'Process')
        }
    }
}
