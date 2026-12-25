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
    $env:GRADLE_USER_HOME = Join-Path $projectTools 'gradle-home'
    $env:TEMP = Join-Path $projectTools 'tmp'
    $env:TMP = $env:TEMP
    $userHome = Join-Path $projectTools 'user-home'
    $env:JAVA_TOOL_OPTIONS = "`"-Duser.home=$userHome`" `"-Djava.io.tmpdir=$($env:TEMP)`""

    foreach ($dir in @($env:ANDROID_USER_HOME, $env:GRADLE_USER_HOME, $env:TEMP, $userHome)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $argsList = @('--no-daemon', '--console=plain', '--project-cache-dir', (Join-Path $projectTools 'project-cache'), '-p', $androidRoot) + $Arguments + $Tasks
    if ($Offline) { $argsList = @('--offline') + $argsList }

    & (Join-Path $androidRoot 'gradlew.bat') @argsList
    if ($LASTEXITCODE -ne 0) {
        throw "Gradle failed with exit code $LASTEXITCODE"
    }
} finally {
    foreach ($name in $names) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
}
