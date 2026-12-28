[CmdletBinding()]
param([switch]$Offline, [switch]$Unsigned, [switch]$PublicRelease)
$ErrorActionPreference = 'Stop'

$androidRoot = $PSScriptRoot
$projectRoot = Split-Path -Parent $androidRoot
$projectTools = Join-Path $projectRoot '.tools\android'
$java = Join-Path $projectTools 'jdk17\bin\java.exe'
$buildTools = Join-Path $projectTools 'sdk\build-tools\37.0.0'

$gradleArguments = @()
if ($PublicRelease) { $gradleArguments += '-Pmana.fcm=false' }
& (Join-Path $androidRoot 'scripts\run-gradle.ps1') -Arguments $gradleArguments -Tasks @(
    ':app:testDebugUnitTest', ':app:lintDebug', ':app:lintRelease',
    ':app:assembleDebug', ':app:assembleRelease'
) -Offline:$Offline

$unsignedApk = Join-Path $androidRoot 'app\build\outputs\apk\release\app-release-unsigned.apk'
if (-not (Test-Path $unsignedApk)) { throw "Unsigned release APK not found: $unsignedApk" }

$stage = Join-Path $androidRoot '.native-build'
$signingDir = Join-Path $androidRoot '.signing'
$distDir = Join-Path $androidRoot 'build\dist'
New-Item -ItemType Directory -Force -Path $stage, $distDir | Out-Null

$gradleBuild = Join-Path $androidRoot 'app\build.gradle.kts'
$versionMatch = Select-String -Path $gradleBuild -Pattern 'versionName\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionMatch) { throw "versionName not found in $gradleBuild" }
$version = $versionMatch.Matches[0].Groups[1].Value

$aligned = Join-Path $stage 'aligned.apk'
$signed = Join-Path $stage "ManaMoe-$version.apk"

& (Join-Path $buildTools 'zipalign.exe') -f -P 16 4 $unsignedApk $aligned
if ($LASTEXITCODE -ne 0) { throw 'zipalign failed' }

if ($PublicRelease) {
    $resources = & (Join-Path $buildTools 'aapt2.exe') dump resources $aligned
    if ($LASTEXITCODE -ne 0 -or !$resources) { throw 'Cannot inspect public APK resources' }
    if ($resources -match 'google_app_id|google_api_key|gcm_defaultSenderId') {
        throw 'Firebase configuration found in public APK'
    }
    Write-Host 'Public APK verified: no Firebase configuration resources.'
}

$keystore = Join-Path $signingDir 'mana-moe-local.jks'
$passFile = Join-Path $signingDir 'mana-moe-local.pass.dpapi'

if ($Unsigned -or -not (Test-Path $keystore) -or -not (Test-Path $passFile)) {
    & (Join-Path $buildTools 'zipalign.exe') -c -P 16 4 $aligned
    if ($LASTEXITCODE -ne 0) { throw 'zipalign verification failed' }
    $destApk = Join-Path $distDir "ManaMoe-$version-unsigned.apk"
    Copy-Item $aligned $destApk -Force
    Write-Host "Unsigned release: $destApk"
    return
}

$secure = ConvertTo-SecureString (Get-Content $passFile -Raw).Trim()
$ptr = [IntPtr]::Zero
try {
    $ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure)
    $env:MANA_MOE_SIGN_PASS = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr)
    & $java -jar (Join-Path $buildTools 'lib\apksigner.jar') sign --ks $keystore --ks-key-alias manamoe --ks-pass env:MANA_MOE_SIGN_PASS --key-pass env:MANA_MOE_SIGN_PASS --out $signed $aligned
    if ($LASTEXITCODE -ne 0) { throw 'apksigner sign failed' }
} finally {
    Remove-Item Env:MANA_MOE_SIGN_PASS -ErrorAction SilentlyContinue
    if ($ptr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr) }
    $secure = $null
}

& (Join-Path $buildTools 'zipalign.exe') -c -P 16 4 $signed
if ($LASTEXITCODE -ne 0) { throw 'zipalign verification failed' }
& $java -jar (Join-Path $buildTools 'lib\apksigner.jar') verify --verbose --print-certs $signed
if ($LASTEXITCODE -ne 0) { throw 'apksigner verification failed' }

$hash = (Get-FileHash $signed -Algorithm SHA256).Hash.ToLowerInvariant()
$destApk = Join-Path $distDir "ManaMoe-$version.apk"
Copy-Item $signed $destApk -Force
[IO.File]::WriteAllText($destApk + '.sha256', "$hash  ManaMoe-$version.apk`n")
Write-Host "MANA_MOE_APK=$destApk"
Write-Host "SHA256=$hash"
