$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\env-rust.ps1"

Push-Location "$manaRoot\server"
try {
    & "$env:CARGO_HOME\bin\cargo.exe" build --locked --release --package mana-moe
    if ($LASTEXITCODE) { throw 'Server build failed' }
    $metadata = & "$env:CARGO_HOME\bin\cargo.exe" metadata --locked --format-version 1 --no-deps
    if ($LASTEXITCODE) { throw 'Cannot read server package version' }
    $version = (($metadata | ConvertFrom-Json).packages | Where-Object name -eq 'mana-moe').version
    if (!$version) { throw 'Missing mana-moe package version' }
} finally {
    Pop-Location
}

Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$dist = [IO.Directory]::CreateDirectory("$manaRoot\dist")
$name = "ManaMoe-Server-$version-windows-x64.zip"
$path = Join-Path $dist.FullName $name
$files = @("$env:CARGO_TARGET_DIR\release\mana-moe.exe", "$manaRoot\server\使用说明.txt")
$files += "$env:CARGO_TARGET_DIR\release\WebView2Loader.dll"
$files += @("$manaRoot\LICENSE", "$manaRoot\THIRD_PARTY_NOTICES.md")
$licenses = Get-ChildItem -LiteralPath "$manaRoot\licenses" -File -Filter '*.txt'
if (!$licenses) { throw 'Missing third-party license texts' }

$stream = [IO.File]::Create($path)
try {
    $archive = [IO.Compression.ZipArchive]::new($stream, 'Create', $false, [Text.Encoding]::UTF8)
    try {
        foreach ($file in $files) {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, $file, [IO.Path]::GetFileName($file)
            ) | Out-Null
        }
        foreach ($license in $licenses) {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, $license.FullName, "licenses/$($license.Name)"
            ) | Out-Null
        }
    } finally {
        $archive.Dispose()
    }
} finally {
    $stream.Dispose()
}

& "$PSScriptRoot\verify-repository.ps1" -SkipGitIndex -ArtifactPaths @($path)

$hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$path.sha256" -Encoding Ascii -Value "$hash  $name"
Write-Output "$path ($((Get-Item -LiteralPath $path).Length) bytes)"
Write-Output "SHA-256 $hash"
