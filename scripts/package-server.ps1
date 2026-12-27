$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\package-common.ps1"

Invoke-RustPackage 'mana-moe' 'ManaMoe-Server-{0}-windows-x64.zip' {
    param($path)
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $files = [ordered]@{
        'mana-moe.exe' = "$env:CARGO_TARGET_DIR\release\mana-moe.exe"
        '使用说明.txt' = "$manaRoot\server\使用说明.txt"
        'WebView2Loader.dll' = "$env:CARGO_TARGET_DIR\release\WebView2Loader.dll"
        'LICENSE' = "$manaRoot\LICENSE"
        'THIRD_PARTY_NOTICES.md' = "$manaRoot\THIRD_PARTY_NOTICES.md"
    }
    foreach ($license in @('Apache-2.0.txt', 'Rust.txt', 'webview2-rs.txt',
        'Microsoft.Web.WebView2-LICENSE.txt', 'Microsoft.Web.WebView2-NOTICE.txt')) {
        $files["licenses/$license"] = "$manaRoot\licenses\$license"
    }

    $archive = [IO.Compression.ZipFile]::Open($path, 'Create', [Text.Encoding]::UTF8)
    try {
        foreach ($member in $files.Keys) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $files[$member], $member)
        }
    } finally {
        $archive.Dispose()
    }

    $archive = [IO.Compression.ZipFile]::OpenRead($path)
    try {
        if ($archive.Entries.Count -ne $files.Count) { throw 'Unexpected ZIP member count' }
        foreach ($member in $files.Keys) {
            $entry = $archive.GetEntry($member)
            if (!$entry -or !$entry.Length) { throw "Missing or empty ZIP member: $member" }
            $stream = $entry.Open()
            try {
                $digest = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash
                if ($digest -ne (Get-FileHash -LiteralPath $files[$member] -Algorithm SHA256).Hash) {
                    throw "ZIP member mismatch: $member"
                }
            } finally { $stream.Dispose() }
        }
    } finally { $archive.Dispose() }
}
