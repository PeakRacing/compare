[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [string]$OutputDirectory = '.tmp/native-portable/windows-x64'
)

$ErrorActionPreference = 'Stop'
$exe = Get-Item -LiteralPath $Executable
if ($exe.PSIsContainer -or $exe.Extension -ne '.exe') { throw 'Pass a native Windows executable.' }
. (Join-Path $PSScriptRoot 'validate-payload.ps1')
Assert-X64Gui $exe.FullName
if ($exe.VersionInfo.ProductName -ne 'CodeComparison Native Preview') {
    throw 'Build the native Windows release before creating the portable executable.'
}
$version = $exe.VersionInfo.ProductVersion
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'The executable must have a release version.' }

$output = New-Item -ItemType Directory -Path $OutputDirectory -Force
$name = "CodeComparison-Native-$version-x64-portable"
$portable = Join-Path $output.FullName "$name.exe"
$hash = (Get-FileHash -LiteralPath $exe.FullName).Hash
if (Test-Path -LiteralPath $portable) {
    if ((Get-FileHash -LiteralPath $portable).Hash -ne $hash) {
        throw "A different portable executable already exists: $portable"
    }
} else {
    $staged = Join-Path $output.FullName ([IO.Path]::GetRandomFileName())
    $copy = [IO.File]::Open($staged, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        try {
            $source = $exe.OpenRead()
            try { $source.CopyTo($copy) } finally { $source.Dispose() }
        } finally {
            $copy.Dispose()
        }
        if ((Get-FileHash -LiteralPath $staged).Hash -ne $hash) {
            throw 'Portable executable payload mismatch.'
        }
        try {
            [IO.File]::Move($staged, $portable)
        } catch [IO.IOException] {
            if (!(Test-Path -LiteralPath $portable -PathType Leaf) -or
                (Get-FileHash -LiteralPath $portable).Hash -ne $hash) { throw }
        }
    } finally {
        [IO.File]::Delete($staged)
    }
}
Get-Item -LiteralPath $portable
