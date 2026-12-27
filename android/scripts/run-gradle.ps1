[CmdletBinding()]
param(
    [string[]]$Tasks = @(':app:testDebugUnitTest', ':app:assembleRelease'),
    [switch]$Offline,
    [string[]]$Arguments = @()
)
$ErrorActionPreference = 'Stop'

$androidRoot = Split-Path -Parent $PSScriptRoot
$projectRoot = Split-Path -Parent $androidRoot
$projectTools = Join-Path $projectRoot '.tools\android'
$gradleHome = Join-Path $projectTools 'gradle-home'

function Assert-OfflineWrapper {
    $file = Join-Path $androidRoot 'gradle\wrapper\gradle-wrapper.properties'
    $properties = ConvertFrom-StringData -StringData (Get-Content -LiteralPath $file -Raw -Encoding UTF8)
    $url = $properties.distributionUrl
    $zip = ([uri]$url).Segments[-1]
    if ($zip -cnotmatch '^gradle-(.+)-(bin|all)\.zip$' -or
        $properties.distributionBase -ne 'GRADLE_USER_HOME' -or $properties.zipStoreBase -ne 'GRADLE_USER_HOME') {
        throw "Offline: cannot locate the Gradle Wrapper distribution configured in $file"
    }
    $version = $Matches[1]
    $dist = [IO.Path]::GetFileNameWithoutExtension($zip)

    # Wrapper names each URL's cache directory with the unsigned MD5 in base 36.
    $md5 = [Security.Cryptography.MD5]::Create()
    try { $bytes = $md5.ComputeHash([Text.Encoding]::UTF8.GetBytes($url)) }
    finally { $md5.Dispose() }
    [array]::Reverse($bytes)
    $number = [bigint]::new([byte[]]($bytes + 0))
    $key = ''
    do {
        $key = '0123456789abcdefghijklmnopqrstuvwxyz'[[int]($number % 36)] + $key
        $number = [bigint]::Divide($number, 36)
    } while ($number -gt 0)

    $cache = Join-Path $gradleHome "$($properties.distributionPath)\$dist\$key"
    $marker = Join-Path $gradleHome "$($properties.zipStorePath)\$dist\$key\$zip.ok"
    $install = Join-Path $cache "gradle-$version"
    $roots = @(Get-ChildItem -LiteralPath $cache -Directory -Force -ErrorAction SilentlyContinue)
    $launchers = @(Get-ChildItem -LiteralPath "$install\lib" -Filter 'gradle-launcher-*.jar' -File -Force -ErrorAction SilentlyContinue)
    if (![IO.File]::Exists($marker) -or $roots.Count -ne 1 -or ![IO.File]::Exists("$install\bin\gradle.bat") -or
        $launchers.Count -ne 1 -or $launchers[0].Name -cne "gradle-launcher-$version.jar" -or !$launchers[0].Length) {
        throw "Offline: missing or incomplete Gradle Wrapper cache for $zip at $cache. Run android\scripts\run-gradle.ps1 once online without -Offline, or restore the complete cache including $zip.ok."
    }
}

if ($Offline) { Assert-OfflineWrapper }
& (Join-Path $PSScriptRoot 'bootstrap.ps1') -Offline:$Offline
$jdkPath = Join-Path $projectTools 'jdk17'
$sdkPath = Join-Path $projectTools 'sdk'
$names = @('JAVA_HOME', 'ANDROID_HOME', 'ANDROID_SDK_ROOT', 'ANDROID_USER_HOME', 'GRADLE_USER_HOME', 'JAVA_TOOL_OPTIONS', 'TEMP', 'TMP')
$previous = @{}
foreach ($name in $names) { $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }

try {
    $env:JAVA_HOME = $jdkPath
    $env:ANDROID_HOME = $sdkPath
    $env:ANDROID_SDK_ROOT = $sdkPath
    $env:ANDROID_USER_HOME = Join-Path $projectTools 'android-user'
    $env:GRADLE_USER_HOME = $gradleHome
    $env:TEMP = Join-Path $projectTools 'tmp'
    $env:TMP = $env:TEMP
    $userHome = Join-Path $projectTools 'user-home'
    $env:JAVA_TOOL_OPTIONS = "`"-Duser.home=$userHome`" `"-Djava.io.tmpdir=$($env:TEMP)`""

    foreach ($dir in @($env:ANDROID_USER_HOME, $env:GRADLE_USER_HOME, $env:TEMP, $userHome)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $argsList = @('--no-daemon', '--console=plain', '--project-cache-dir', (Join-Path $projectTools 'project-cache'), '-p', $androidRoot) + $Arguments + $Tasks
    if ($Offline) { $argsList = @('--offline', '--gradle-user-home', $gradleHome) + $argsList }

    & (Join-Path $androidRoot 'gradlew.bat') @argsList
    if ($LASTEXITCODE -ne 0) {
        throw "Gradle failed with exit code $LASTEXITCODE"
    }
} finally {
    foreach ($name in $names) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
}
