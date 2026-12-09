[CmdletBinding()]
param(
    [string]$Executable,
    [string]$OutputDirectory = '.tmp/native-package/windows-x64',
    [string]$MakeNsis,
    [string]$TestDirectory,
    [string]$TestVersion,
    [string]$TestRegistrationId
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($env:OS -ne 'Windows_NT') { throw 'The native x64 package is built on Windows.' }
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../../..')).ProviderPath
$buildRoot = Join-Path $repo '.tmp'
$prototype = Join-Path $repo 'apps/native-prototype'

function Resolve-BuildDirectory([string]$Path) {
    if (![IO.Path]::IsPathRooted($Path)) { $Path = Join-Path $repo $Path }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\')
    $prefix = $buildRoot + '\'
    if (!$full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Package outputs and isolated install roots must be below $buildRoot"
    }
    $cursor = $full
    while ($cursor -eq $buildRoot -or $cursor.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        $existing = Get-Item -LiteralPath $cursor -Force -ErrorAction SilentlyContinue
        if ($existing -and ($existing.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing a redirected package directory: $cursor"
        }
        $cursor = Split-Path -Parent $cursor
    }
    return $full
}

. (Join-Path $PSScriptRoot 'validate-payload.ps1')

if (!$Executable) {
    $Executable = Join-Path $prototype 'target/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe'
}
$exe = (Get-Item -LiteralPath $Executable).FullName
Assert-X64Gui $exe
$cargoManifest = Get-Content -LiteralPath (Join-Path $prototype 'Cargo.toml') -Raw
$packageVersion = [regex]::Match($cargoManifest, '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"')
if (!$packageVersion.Success) {
    throw 'A numeric package version is required for Windows setup.'
}
$version = $packageVersion.Groups[1].Value
$isolated = ![string]::IsNullOrWhiteSpace($TestDirectory)
if ($TestRegistrationId -and (!$isolated -or $TestRegistrationId -cnotmatch '^[a-f0-9]{32}$')) {
    throw 'Test registration requires an isolated directory and a lowercase GUID without hyphens.'
}
if ($TestVersion) {
    if (!$isolated -or $TestVersion -notmatch '^\d+\.\d+\.\d+$') {
        throw 'A version override is only supported for isolated file QA.'
    }
    $version = $TestVersion
}
if (!$isolated) {
    $resource = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe)
    if ($resource.ProductName -ne 'CodeComparison Native Preview' -or $resource.ProductVersion -ne $version) {
        throw "Build the native release with Windows resources before packaging version $version."
    }
}

if (!$MakeNsis) {
    $command = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($command) {
        $MakeNsis = $command.Source
    } else {
        $cached = Join-Path $env:LOCALAPPDATA 'tauri/NSIS/makensis.exe'
        if (Test-Path -LiteralPath $cached -PathType Leaf) { $MakeNsis = $cached }
    }
}
if (!$MakeNsis) { throw 'Pass -MakeNsis with the path to the NSIS 3 compiler.' }
$compiler = (Get-Item -LiteralPath $MakeNsis).FullName
$targetDir = Resolve-BuildDirectory $OutputDirectory
$suffix = if ($TestRegistrationId) { 'registration-qa' } elseif ($isolated) { 'file-qa' } else { 'setup' }
$setup = Join-Path $targetDir "CodeComparison-Native-$version-x64-$suffix.exe"
if ((Test-Path -LiteralPath $targetDir) -and (Get-ChildItem -LiteralPath $targetDir -Force | Select-Object -First 1)) {
    throw 'Choose a fresh package output directory.'
}
$icon = (Get-Item -LiteralPath (Join-Path $repo 'apps/desktop/src-tauri/icons/icon.ico')).FullName
$isolatedDir = if ($isolated) { Resolve-BuildDirectory $TestDirectory } else { $null }
$testPrograms = if ($TestRegistrationId) {
    Resolve-BuildDirectory (Join-Path (Split-Path -Parent $isolatedDir) 'Start Menu')
}
$source = Join-Path $PSScriptRoot 'native.nsi'
foreach ($path in @($exe, $setup, $icon, $isolatedDir, $testPrograms)) {
    if ($path -match '[\x00-\x1F"$]') {
        throw 'NSIS input and output paths cannot contain dollar signs, quotes, or control characters.'
    }
}
$null = New-Item -ItemType Directory -Path $targetDir -Force
$defines = @(
    '/V3', '/WX', '/INPUTCHARSET', 'UTF8',
    "/DCCMP_EXE=$exe", "/DCCMP_OUT=$setup", "/DCCMP_ICON=$icon", "/DCCMP_VERSION=$version"
)
if ($isolated) { $defines += "/DCCMP_TEST_DIR=$isolatedDir" }
if ($TestRegistrationId) {
    $defines += "/DCCMP_TEST_REGISTRATION=$TestRegistrationId", "/DCCMP_TEST_PROGRAMS=$testPrograms"
}
$log = Join-Path $targetDir 'makensis.log'
& $compiler @defines $source 2>&1 | Set-Content -LiteralPath $log -Encoding UTF8
if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $setup -PathType Leaf)) {
    Get-Content -LiteralPath $log -Tail 30 | Write-Host
    throw "NSIS did not build the package. See $log"
}
$output = Get-Item -LiteralPath $setup
if ($output.Length -gt 20MB) { throw "NSIS output exceeds the 20 MiB budget: $setup" }
[pscustomobject]@{
    file = $output.Name
    version = $version
    isolated = $isolated
    test_registration = [bool]$TestRegistrationId
    installer_bytes = $output.Length
    installer_sha256 = (Get-FileHash -LiteralPath $setup).Hash
    payload_bytes = (Get-Item -LiteralPath $exe).Length
    payload_sha256 = (Get-FileHash -LiteralPath $exe).Hash
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $targetDir 'package.json') -Encoding UTF8
Write-Output $setup
