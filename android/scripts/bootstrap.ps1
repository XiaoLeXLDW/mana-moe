[CmdletBinding()]
param([switch]$Offline)
$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$tools = Join-Path $repo '.tools\android'
$downloads = Join-Path $tools 'downloads'
New-Item -ItemType Directory -Force -Path $downloads, "$tools\gradle-home" | Out-Null

function Install-AndroidArchive($relativePath, $marker, $archive, $url, $algorithm, $digest) {
    $target = Join-Path $tools $relativePath
    $check = Join-Path $target $marker
    $complete = Join-Path $target '.bootstrap-complete'
    if ((Test-Path -LiteralPath $check) -and (Test-Path $complete) -and
        (Get-Content $complete -Raw).Trim() -eq $digest) { return }

    $zip = Join-Path $downloads $archive
    if (!(Test-Path $zip) -or (Get-FileHash $zip -Algorithm $algorithm).Hash -ne $digest) {
        if ($Offline) { throw "Offline: missing or invalid $zip" }
        & curl.exe --fail --location --silent --show-error --retry 3 --output $zip $url
        if ($LASTEXITCODE -ne 0 -or (Get-FileHash $zip -Algorithm $algorithm).Hash -ne $digest) {
            throw "Download or checksum failure: $url"
        }
    }
    New-Item -ItemType Directory -Force -Path $target | Out-Null
    & tar.exe -xf $zip -C $target --strip-components 1
    if ($LASTEXITCODE -ne 0 -or !(Test-Path $check)) { throw "Extraction failed: $zip" }
    Set-Content -LiteralPath $complete -Value $digest
}

Install-AndroidArchive 'jdk17' 'bin\javac.exe' 'jdk17.zip' `
    'https://aka.ms/download-jdk/microsoft-jdk-17.0.21.1-1-windows-x64.zip' SHA256 '364901796B376C427B4A0FF1CAEBC7ED37C0B055D6A1846B2E2258FC3B166683'
$google = 'https://dl.google.com/android/repository'
Install-AndroidArchive 'sdk\platform-tools' 'adb.exe' 'platform-tools.zip' `
    "$google/platform-tools_r37.0.3-win.zip" SHA1 '7fea85bc18d0480bc81d3603952d666f49496e5a'
Install-AndroidArchive 'sdk\platforms\android-37.0' 'android.jar' 'platform.zip' `
    "$google/platform-37.0_r02.zip" SHA1 'ed8ebf7f8822a4de5686d427f237d2fa30ff7410'
Install-AndroidArchive 'sdk\build-tools\37.0.0' 'zipalign.exe' 'build-tools.zip' `
    "$google/build-tools_r37_windows.zip" SHA1 'e9c97e26b5b5678002e9d3fed632c841ae62d99f'

# AGP's legacy SDK scanner cannot infer a decimal API level from source.properties.
# Describe the pinned platform-37.0_r02 archive using repository2/04 metadata.
$platformManifest = Join-Path $tools 'sdk\platforms\android-37.0\package.xml'
if (!(Test-Path $platformManifest)) {
    @"
<repo:repository xmlns:repo="http://schemas.android.com/repository/android/common/02"
    xmlns:sdk="http://schemas.android.com/sdk/android/repo/repository2/04"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
    <localPackage path="platforms;android-37.0">
        <type-details xsi:type="sdk:platformDetailsType">
            <api-level>37.0</api-level>
            <codename></codename>
            <extension-level>22</extension-level>
            <base-extension>true</base-extension>
            <layoutlib api="15"/>
        </type-details>
        <revision><major>2</major></revision>
        <display-name>Android SDK Platform 37.0</display-name>
    </localPackage>
</repo:repository>
"@ | Set-Content -LiteralPath $platformManifest -Encoding UTF8
}
