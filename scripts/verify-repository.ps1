param(
    [string[]]$ArtifactPaths = @(),
    [switch]$SkipGitIndex
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$required = @(
    'README.md','LICENSE','CHANGELOG.md','CONTRIBUTING.md','SECURITY.md','THIRD_PARTY_NOTICES.md',
    '.editorconfig','.gitattributes','.gitignore','docs/BUILDING.md','docs/FAQ.md','docs/PRIVACY.md',
    'docs/API_CONTRACT.md','assets/branding/mana-moe-icon-source.png','licenses/Apache-2.0.txt','licenses/Rust.txt',
    'scripts/generate-notices.py','server/README.md','server/crates/mana-moe-relay/README.md',
    '.github/workflows/server.yml','.github/workflows/android.yml','.github/pull_request_template.md',
    '.github/ISSUE_TEMPLATE/bug_report.yml','.github/ISSUE_TEMPLATE/feature_request.yml',
    '.github/ISSUE_TEMPLATE/config.yml','scripts/verify-repository.ps1','scripts/package-server.ps1','scripts/package-relay.ps1',
    'scripts/package-common.ps1','scripts/bootstrap-rust.ps1','scripts/env-rust.ps1','server/Cargo.toml','server/Cargo.lock',
    'server/rust-toolchain.toml','server/fixtures/README.md','server/fixtures/fcm-test-only.pem',
    'server/crates/mana-core/Cargo.toml','server/crates/mana-moe/Cargo.toml','server/crates/mana-moe-relay/Cargo.toml',
    'server/crates/mana-moe/mana-moe.ico','android/build.ps1','android/app/build.gradle.kts',
    'android/gradlew','android/gradle/wrapper/gradle-wrapper.jar','android/gradle/wrapper/gradle-wrapper.properties'
)
$protected = '(^|/)(dist|\.tools|\.local|\.signing|\.secrets|target|build|\.gradle|\.kotlin)/|^(daemon|bridge|relay|tests|brand)/|^scripts/dev/export_.*\.py$|^docs/.*_TASK\.md$|\.(apk|aab|zip|tar\.gz|jks|keystore|p12|pfx|key|pem|dpapi|pass|log)$|(^|/)(google-services\.json|local\.properties|\.env(?:\..*)?|[^/]*(?:firebase|service[-_]?account)[^/]*\.json)$'

$runtimeFile = '(^|[\\/])(?:(?:relay-state|pending-relay-rotation)[^\\/]*\.(?:json(?:\.[^\\/]*|~)?|bak|old|tmp)|config\.json(?:\.[^\\/]+\.bak)?|\.mana-[^\\/]*\.tmp)$'
$patterns = @{
    'local user path' = '(?i)(?<![A-Za-z0-9])[A-Za-z]:[\\/]+(?:Users|Documents and Settings)[\\/]|(?<![A-Za-z0-9])[D-Z]:(?:\\|/(?!/))|(?<![A-Za-z0-9_])/(?:Users|home)/(?!(?:runner|ubuntu|user|example|alice|bob)\b)[A-Za-z0-9._-]+/'
    'credential' = '-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----(?!")|\b(?:gh[pousr]_[a-z0-9]{30,}|github_pat_[a-z0-9_]{40,}|AKIA[A-Z0-9]{16}|AIza[\w-]{35}|sk-[\w-]{20,}|eyJ[\w-]{10,}\.[\w-]{10,}\.[\w-]{10,})|Bearer\s+[\w.+/=-]{20,}|(?:token|password|api[_-]?key|client_secret|private_key)["'']?\s*[:=]\s*["''](?!fixture_token_1234567890?")[\w.+/=-]{20,}|"type"\s*:\s*"service_account"'
    'email' = '[\w.+%-]+@(?!(?:users\.noreply\.github\.com|example\.(?:invalid|org|net|com))\b)[\w-]+(?:\.[\w-]+)*\.[a-z]{2,}\b'
}

# Decode JSON fields independently so nested objects, duplicate keys and embedded examples
# are checked even when the enclosing file is not a JSON document.
$jsonString = '"(?:[^"\\\x00-\x1f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"'
$jsonField = [regex]::new("(?<key>$jsonString)\s*:\s*(?<value>$jsonString)")
function Test-JsonCredential([string]$Text, [string]$Path) {
    if ($Text -notmatch 'token|\\u') { return $false }
    foreach ($field in $jsonField.Matches($Text)) {
        $key = $field.Groups['key'].Value
        if ($key -notmatch 'token"|\\u') { continue }
        # A temporary prefix prevents ConvertFrom-Json from converting ISO-like tokens to DateTime.
        $quoted = $field.Groups['value'].Value.Insert(1, '#')
        $pair = ConvertFrom-Json -InputObject ('{"key":' + $key + ',"value":' + $quoted + '}')
        if ($pair.key -notmatch '(?:^|[._-])token$|^(?:bearer|ntfy|fcm|access|refresh)Token$') { continue }
        $value = $pair.value.Substring(1)
        if ($value -cnotmatch '^[\x21-\x7e]{16,256}\z') { continue }
        if ($value -cin @('<PC_ACCESS_TOKEN>', 'fixture_token_123456789', 'fixture_token_1234567890')) { continue }
        if ($Path -ceq 'server/crates/mana-moe/src/http/tests.rs' -and
            $value -cin @('ntfy-private-token', 'relay-private-token')) { continue }
        return $true
    }
    return $false
}

# Build dynamic runtime host/path patterns without storing any machine-specific values in source control.
$dynamicPatterns = [Collections.Generic.List[string]]::new()
foreach ($dirVal in @($root, $env:USERPROFILE, $env:HOME)) {
    if ([string]::IsNullOrWhiteSpace($dirVal)) { continue }
    $trimmed = $dirVal.TrimEnd('\', '/')
    if ($trimmed.Length -lt 4) { continue }
    $dynamicPatterns.Add([regex]::Escape($trimmed))
    $dynamicPatterns.Add([regex]::Escape(($trimmed -replace '\\', '/')))
}
foreach ($hostVal in @($env:COMPUTERNAME, [Environment]::MachineName)) {
    if ([string]::IsNullOrWhiteSpace($hostVal)) { continue }
    $h = $hostVal.Trim()
    if ($h.Length -lt 3 -or $h -match '^(?i)(?:fv-az|runner|localhost|ubuntu|windows)') { continue }
    $escaped = [regex]::Escape($h)
    $dynamicPatterns.Add('(?:\\\\|://(?:[^/\s@]+@)?|(?<![\w-])(?:host(?:name)?|computer_?name|machine_?name)["'']?\s*[:=]\s*["'']?)' +
        $escaped + '(?=[:/\\?#\s"'',}\]]|$)')
}
$dynamicRegex = if ($dynamicPatterns.Count) {
    [regex]::new(($dynamicPatterns | Select-Object -Unique) -join '|', [Text.RegularExpressions.RegexOptions]::IgnoreCase)
} else { $null }

# Optional untracked local denylist (.local/verify-denylist.txt).
$localDenylistPath = Join-Path $root '.local\verify-denylist.txt'
$localDenyRegexes = [Collections.Generic.List[regex]]::new()
if (Test-Path -LiteralPath $localDenylistPath) {
    foreach ($line in Get-Content -LiteralPath $localDenylistPath -Encoding UTF8) {
        $entry = $line.Trim()
        if (!$entry -or $entry.StartsWith('#')) { continue }
        $localDenyRegexes.Add([regex]::new($entry, [Text.RegularExpressions.RegexOptions]::IgnoreCase))
    }
}

$privateIp = '(?<![\d.])(?:10\.\d+|172\.(?:1[6-9]|2\d|3[01])|192\.168|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d+\.\d+(?!\d|\.\d)'
$issues = [Collections.Generic.List[string]]::new()
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$latin1 = [Text.Encoding]::GetEncoding('ISO-8859-1')

if (-not $SkipGitIndex) {
    $files = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    $previous = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = $utf8
        $entries = @(git -C $root -c core.quotepath=false ls-files --stage)
        if ($LASTEXITCODE -or !$entries.Count) { throw 'Cannot read Git index.' }
    } finally { [Console]::OutputEncoding = $previous }
    foreach ($entry in $entries) {
        if ($entry -notmatch '^100(644|755) ([a-f0-9]+) 0\t(.+)$') { throw 'Unsupported or unresolved index entry.' }
        $files.Add($Matches[3], $Matches[2])
        if ($Matches[3] -eq 'android/gradlew' -and $Matches[1] -ne '755') { $issues.Add('gradlew must be executable') }
    }
    foreach ($name in $required) {
        if (!$files.ContainsKey($name)) { $issues.Add("Missing: $name") }
    }

    # Read exact staged blobs, including when the working tree differs. One Git process for all files.
    $git = [Diagnostics.Process]::new()
    $git.StartInfo = [Diagnostics.ProcessStartInfo]::new('git', 'cat-file --batch')
    $git.StartInfo.WorkingDirectory = $root
    $git.StartInfo.UseShellExecute = $false
    $git.StartInfo.RedirectStandardInput = $true
    $git.StartInfo.RedirectStandardOutput = $true
    $git.StartInfo.StandardOutputEncoding = $utf8
    [void]$git.Start()
    $stream = $git.StandardOutput.BaseStream
    try {
        foreach ($path in $files.Keys) {
            $oid = $files[$path]
            if ($path -ceq 'server/fixtures/fcm-test-only.pem') {
                if ($oid -ne '974a25b4dd1bbfb63f7c4c6a12de6beec15cc0cb') { $issues.Add('Unexpected test key') }
                continue
            }
            if ($path -match $protected -or $path -match $runtimeFile) { $issues.Add("Protected path: $path") }
            if ($dynamicRegex -and $dynamicRegex.IsMatch($path)) { $issues.Add("runtime host/path in $path") }
            foreach ($rx in $localDenyRegexes) {
                if ($rx.IsMatch($path)) { $issues.Add("local denylist match in $path"); break }
            }

            $git.StandardInput.WriteLine($oid)
            $git.StandardInput.Flush()
            $header = ''
            while (($ch = $stream.ReadByte()) -ne 10) {
                if ($ch -lt 0) { throw 'Git batch ended early.' }
                $header += [char]$ch
            }
            if ($header -notmatch "^$oid blob (\d+)$") { throw "Invalid blob: $path" }
            $size = [int64]$Matches[1]
            if ($size -gt 2MB) { throw "Over 2 MiB: $path" }
            $bytes = [byte[]]::new($size)
            for ($pos = 0; $pos -lt $size; $pos += $read) {
                $read = $stream.Read($bytes, $pos, $size - $pos)
                if (!$read) { throw "Truncated blob: $path" }
            }
            if ($stream.ReadByte() -ne 10) { throw 'Invalid batch delimiter.' }
            if (!$size -and $path -cin $required) { $issues.Add("Empty: $path") }
            if ($path -match '\.(jar|ico|png|webp|jpe?g)$') { continue }
            $body = $utf8.GetString($bytes)
            foreach ($kind in $patterns.Keys) {
                if ($path -match $patterns[$kind] -or $body -match $patterns[$kind] -or
                    ($kind -eq 'credential' -and (Test-JsonCredential $body $path))) { $issues.Add("$kind in $path") }
            }
            if ($dynamicRegex -and $dynamicRegex.IsMatch($body)) { $issues.Add("runtime host/path in $path") }
            foreach ($rx in $localDenyRegexes) {
                if ($rx.IsMatch($body)) { $issues.Add("local denylist match in $path"); break }
            }
            foreach ($ip in [regex]::Matches($body, $privateIp)) {
                # Synthetic adapter ranking and pairing cases only.
                if ($path -eq 'server/crates/mana-moe/src/pairing.rs' -and
                    $ip.Value -match '^(?:10\.0\.0\.[129]|172\.25\.1\.1|172\.20\.1\.3|192\.168\.99\.2|100\.70\.1\.1)$') { continue }
                if ($path -in @('android/app/src/test/java/moe/mana/app/ManaContractTest.kt', 'android/app/src/test/java/moe/mana/app/PairingTest.kt') -and
                    $ip.Value -match '^(?:10\.0\.0\.1|172\.16\.0\.1|172\.31\.255\.254|192\.168\.0\.5)$') { continue }
                $issues.Add("Private IP in $path")
                break
            }
            if ($path -match '\.ps1$') {
                if ($body -match '[^\x00-\x7f]' -and $body[0] -ne [char]0xfeff) { $issues.Add("Missing UTF-8 BOM: $path") }
                $errors = $null
                [void][Management.Automation.Language.Parser]::ParseInput($body.TrimStart([char]0xfeff), [ref]$null, [ref]$errors)
                if ($errors.Count) { $issues.Add("PowerShell syntax: $path") }
            }
            if ($path -eq 'android/gradlew' -and $body.Contains([string][char]13)) { $issues.Add('gradlew requires LF') }
        }
    } finally {
        $git.StandardInput.Close()
        $stream.Close()
        $git.WaitForExit()
        $git.Dispose()
    }
}

if ($ArtifactPaths.Count) {
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $binaryPathRx = [regex]::new('(?i)[A-Za-z]:[\\/]+(?:Users|Documents and Settings)[\\/]+[A-Za-z0-9._-]+|[D-Z]:\\[A-Za-z0-9._-]{3,}')

    function Test-ArtifactBlob([string]$Label, [byte[]]$Blob) {
        if ($Label -match '\.json$' -and (Test-JsonCredential $utf8.GetString($Blob) $Label)) {
            $issues.Add("credential in $Label")
        }
        foreach ($view in @($latin1.GetString($Blob), [Text.Encoding]::Unicode.GetString($Blob))) {
            if ($binaryPathRx.IsMatch($view)) {
                $issues.Add("binary local path leak in $Label")
                return
            }
            if ($dynamicRegex -and $dynamicRegex.IsMatch($view)) {
                $issues.Add("binary runtime host/path leak in $Label")
                return
            }
            foreach ($rx in $localDenyRegexes) {
                if ($rx.IsMatch($view)) {
                    $issues.Add("binary local denylist match in $Label")
                    return
                }
            }
        }
    }

    foreach ($artifact in $ArtifactPaths) {
        if (-not (Test-Path -LiteralPath $artifact)) {
            $issues.Add("Missing artifact: $artifact")
            continue
        }
        $resolved = (Resolve-Path -LiteralPath $artifact).Path
        $leaf = [IO.Path]::GetFileName($resolved)
        if ($leaf -match $runtimeFile) { $issues.Add("Protected path: $leaf") }
        if ($leaf -match '\.(zip|apk|jar)$') {
            $zip = [IO.Compression.ZipFile]::OpenRead($resolved)
            try {
                foreach ($entry in $zip.Entries) {
                    if ($entry.FullName -match $runtimeFile) { $issues.Add("Protected path: $leaf!$($entry.FullName)") }
                    if ($entry.Length -le 0) { continue }
                    $ms = [IO.MemoryStream]::new()
                    try {
                        $es = $entry.Open()
                        try { $es.CopyTo($ms) } finally { $es.Dispose() }
                        Test-ArtifactBlob "$leaf!$($entry.FullName)" ($ms.ToArray())
                    } finally {
                        $ms.Dispose()
                    }
                }
            } finally {
                $zip.Dispose()
            }
        } else {
            Test-ArtifactBlob $leaf ([IO.File]::ReadAllBytes($resolved))
        }
    }
}

if ($issues.Count) {
    $issues | ForEach-Object { Write-Host "FAIL: $_" }
    throw "Repository check failed ($($issues.Count))."
}
$summaryParts = [Collections.Generic.List[string]]::new()
if (-not $SkipGitIndex) { $summaryParts.Add("$($files.Count) indexed files") }
if ($ArtifactPaths.Count) { $summaryParts.Add("$($ArtifactPaths.Count) release artifact(s)") }
Write-Host "PASS: $($summaryParts -join ' + '); privacy, paths, credentials, format, and artifact hygiene verified."
