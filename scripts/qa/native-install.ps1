[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PreviousExecutable,
    [string]$Executable,
    [string]$MakeNsis,
    [switch]$WithRegistration,
    # Requires an Executable built with the windows-qa feature.
    [switch]$WithMergeProbe
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).ProviderPath
$prototype = Join-Path $repo 'apps/desktop'
$packer = Join-Path $prototype 'packaging/windows/pack.ps1'
if (!$Executable) {
    $Executable = Join-Path $prototype 'target/x86_64-pc-windows-msvc/release/Compare.exe'
}
$old = (Get-Item -LiteralPath $PreviousExecutable).FullName
$new = (Get-Item -LiteralPath $Executable).FullName
$oldHash = (Get-FileHash -LiteralPath $old).Hash
$newHash = (Get-FileHash -LiteralPath $new).Hash
if ($oldHash -eq $newHash) { throw 'Choose two distinct native x64 release payloads.' }
$resource = [Diagnostics.FileVersionInfo]::GetVersionInfo($new)
if ($resource.ProductName -ne 'Compare' -or $resource.ProductVersion -notmatch '^\d+\.\d+\.\d+$') {
    throw 'The current payload must be a native release with version resources.'
}
$newVersion = $resource.ProductVersion
$oldVersion = '0.0.0'
if ($newVersion -eq $oldVersion) { throw 'The current release must be newer than 0.0.0.' }
$qaId = [Guid]::NewGuid().ToString('N')
$qaRoot = Join-Path $repo ('.tmp/qa-native-parity/native-install-' + $qaId)
$install = Join-Path $qaRoot '隔离 安装目录'
$decoy = Join-Path $qaRoot 'must not install here'
$programs = Join-Path $qaRoot 'Start Menu'
$shortcut = Join-Path $programs 'Compare.lnk'
$registrationKey = "Software\CodeComparisonNativeSetupQA-$qaId"
$registry = $null
$qaParameters = @{ MakeNsis = $MakeNsis; TestDirectory = $install }
if ($WithRegistration) {
    $qaParameters.TestRegistrationId = $qaId
}

$app = Join-Path $install 'Compare.exe'
$uninstaller = Join-Path $install 'ccmp-native-uninstall.exe'
$marker = Join-Path $install '.ccmp-native-install.ini'
$stage = Join-Path $install '.ccmp-native-staging'
$checks = [Collections.Generic.List[string]]::new()

function Get-NativeSettingsHash([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
    }
    return $null
}

# Match NativeSettingsStore::user_profile, including hosts with redirected
# roaming profiles. Only observe the real file; all test writes use fixtures.
$userSettings = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'CodeComparison/Native/settings.json'
$initialSettingsHash = Get-NativeSettingsHash $userSettings

function Invoke-Hidden([string]$Path, [string]$Arguments, [string]$Output) {
    $options = @{
        FilePath = $Path
        ArgumentList = $Arguments
        WorkingDirectory = $qaRoot
        WindowStyle = 'Hidden'
        PassThru = $true
    }
    if ($Output) {
        $options.RedirectStandardOutput = $Output
        $options.RedirectStandardError = "$Output.err"
    }
    $process = Start-Process @options
    try {
        if (!$process.WaitForExit(30000)) {
            $process.Kill()
            throw "Process timed out: $Path"
        }
        return $process.ExitCode
    } finally {
        $process.Dispose()
    }
}

function Expect-Exit([string]$Path, [string]$Arguments, [int]$Expected) {
    $actual = Invoke-Hidden $Path $Arguments
    if ($actual -ne $Expected) { throw "$Path returned $actual, expected $Expected." }
}

function Open-TestLock([string]$Path) {
    # Windows may briefly retain an image or a scanning handle after a
    # child exits. Retry only a sharing violation, with a fixed limit.
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        try {
            return [IO.File]::Open($Path, 'Open', 'Read', 'None')
        } catch {
            if (($_.Exception.GetBaseException().HResult -band 0xffff) -ne 32 -or $elapsed.ElapsedMilliseconds -ge 2000) {
                throw
            }
            Start-Sleep -Milliseconds 50
        }
    }
}

function Check-Registration([string]$ExpectedVersion) {
    if (!$WithRegistration) { return }
    $entry = $registry.OpenSubKey($registrationKey)
    if (!$ExpectedVersion) {
        if ($entry) {
            $entry.Dispose()
            throw 'The isolated installation left an application entry.'
        }
        return
    }
    if (!$entry) { throw 'The application entry is missing.' }
    try {
        $expected = @{
            DisplayName = 'Compare'
            DisplayVersion = $ExpectedVersion
            DisplayIcon = ('"{0}",0' -f $app)
            InstallLocation = $install
            UninstallString = ('"{0}"' -f $uninstaller)
            QuietUninstallString = ('"{0}" /S' -f $uninstaller)
            NoModify = 1
            NoRepair = 1
            Publisher = 'CodeComparison'
        }
        foreach ($name in $expected.Keys) {
            if ($entry.GetValue($name) -cne $expected[$name]) {
                throw "Incorrect application entry value: $name"
            }
        }
    } finally {
        $entry.Dispose()
    }
    if (!(Test-Path -LiteralPath $shortcut -PathType Leaf)) { throw 'The Start menu shortcut is missing.' }
    $link = Get-InstallShortcut $shortcut
    if ($link.Path -ine $app -or $link.WorkingDirectory -ine $install) {
        throw "Incorrect shortcut target '$($link.Path)' (expected '$app') or working directory '$($link.WorkingDirectory)' (expected '$install')."
    }
}

# Shell automation exposes Unicode paths even on runners whose ANSI code page
# cannot represent the installation directory. Never resolve or launch the link.
function Get-InstallShortcut([string]$Path, [string]$NewTarget) {
    $shell = New-Object -ComObject Shell.Application
    $folder = $item = $link = $null
    try {
        $folder = $shell.NameSpace([IO.Path]::GetDirectoryName($Path))
        $item = $folder.ParseName([IO.Path]::GetFileName($Path))
        $link = $item.GetLink
        if ($NewTarget) {
            $link.Path = $NewTarget
            $link.Save($Path)
        } else {
            [pscustomobject]@{ Path = $link.Path; WorkingDirectory = $link.WorkingDirectory }
        }
    } finally {
        foreach ($object in @($link, $item, $folder, $shell)) {
            if ($object) { $null = [Runtime.InteropServices.Marshal]::ReleaseComObject($object) }
        }
    }
}

function Check-Installation([string]$ExpectedHash, [string]$ExpectedVersion, [bool]$DecoyCreated = $false) {
    if ((Get-FileHash -LiteralPath $app).Hash -ne $ExpectedHash) { throw 'The installed payload changed.' }
    if (!(Test-Path -LiteralPath $uninstaller -PathType Leaf)) { throw 'The uninstaller is missing.' }
    if (!(Get-Content -LiteralPath $marker | Where-Object { $_ -eq "Version=$ExpectedVersion" })) {
        throw 'The installed version marker is incorrect.'
    }
    if (Test-Path -LiteralPath $stage) { throw 'The operation left staging files behind.' }
    if (!$DecoyCreated -and (Test-Path -LiteralPath $decoy)) {
        throw 'The isolated package followed a path override.'
    }
    Check-Registration $ExpectedVersion
}

function Test-BlockedShortcut {
    Set-Content -LiteralPath $shortcut -Value 'Pre-existing Start menu file.'
    $occupiedHash = (Get-FileHash -LiteralPath $shortcut).Hash
    Expect-Exit $setupA '/S' 2
    if ((Get-FileHash -LiteralPath $shortcut).Hash -ne $occupiedHash) {
        throw 'First install overwrote a pre-existing Start menu file.'
    }
    Check-Registration
    foreach ($path in $app,$uninstaller,$marker,$stage) {
        if (Test-Path -LiteralPath $path) { throw "Failed setup left a file behind: $path" }
    }
    Remove-Item -LiteralPath $shortcut
    $checks.Add('preserved a pre-existing Start menu file on first install')
    $null = New-Item -ItemType Directory -Path $shortcut
    $note = Join-Path $shortcut 'keep.txt'
    Set-Content -LiteralPath $note -Value 'Unrelated contents at the shortcut path.'
    $hash = (Get-FileHash -LiteralPath $note).Hash
    Expect-Exit $setupA '/S' 2
    foreach ($path in $app,$uninstaller,$marker,$stage) {
        if (Test-Path -LiteralPath $path) { throw "Failed setup left a file behind: $path" }
    }
    Check-Registration
    if ((Get-FileHash -LiteralPath $note).Hash -ne $hash) { throw 'Setup modified the unrelated shortcut directory.' }
    Remove-Item -LiteralPath $note
    Remove-Item -LiteralPath $shortcut
    $checks.Add('rolled back setup and registration when the shortcut could not be created')
}

try {
    if ($WithRegistration) {
        $registry = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
            [Microsoft.Win32.RegistryHive]::CurrentUser, [Microsoft.Win32.RegistryView]::Registry64
        )
        $existing = $registry.OpenSubKey($registrationKey)
        if ($existing) {
            $existing.Dispose()
            $registry.Dispose()
            $registry = $null
            throw 'The test registry key must be new.'
        }
        $null = New-Item -ItemType Directory -Path $programs -Force
    }
    $setupA = & $packer @qaParameters -Executable $old -OutputDirectory (Join-Path $qaRoot 'previous') -TestVersion $oldVersion
    $setupB = & $packer @qaParameters -Executable $new -OutputDirectory (Join-Path $qaRoot 'candidate') -TestVersion $newVersion

    $null = New-Item -ItemType Directory -Path $install
    Set-Content -LiteralPath $app -Value 'unrelated file'
    $occupiedHash = (Get-FileHash -LiteralPath $app).Hash
    Expect-Exit $setupA "/S /D=$decoy" 2
    if ((Get-FileHash -LiteralPath $app).Hash -ne $occupiedHash -or (Test-Path -LiteralPath $marker)) {
        throw 'Setup overwrote an unrelated file.'
    }
    Remove-Item -LiteralPath $app
    $checks.Add('refused to overwrite a file without an ownership marker')
    if ($WithRegistration) { Test-BlockedShortcut }

    Expect-Exit $setupA "/S /D=$decoy" 0
    Check-Installation $oldHash $oldVersion
    $checks.Add('installed the prior x64 payload with an exact SHA-256 match')

    $notes = Join-Path $install '用户笔记.txt'
    $profile = Join-Path $qaRoot 'fixture-profile/CodeComparison/Native'
    $null = New-Item -ItemType Directory -Path $profile -Force
    $settings = Join-Path $profile 'settings.json'
    Set-Content -LiteralPath $notes -Value 'keep this file' -Encoding UTF8
    Set-Content -LiteralPath $settings -Value '{"theme":"dark"}' -Encoding UTF8
    $notesHash = (Get-FileHash -LiteralPath $notes).Hash
    $settingsHash = (Get-FileHash -LiteralPath $settings).Hash
    $uninstallerHash = (Get-FileHash -LiteralPath $uninstaller).Hash

    # Lock the second file: the first rename succeeds and must be rolled back.
    $lock = Open-TestLock $uninstaller
    try {
        Expect-Exit $setupB '/S' 2
    } finally {
        $lock.Dispose()
    }
    Check-Installation $oldHash $oldVersion
    if ((Get-FileHash -LiteralPath $uninstaller).Hash -ne $uninstallerHash) {
        throw 'Rollback changed the prior uninstaller.'
    }
    $checks.Add('restored the prior payload after a locked uninstaller interrupted upgrade')

    $null = New-Item -ItemType Directory -Path $stage
    $recovery = Join-Path $stage 'recovery.txt'
    Set-Content -LiteralPath $recovery -Value 'staging belongs to another operation'
    Expect-Exit $setupB '/S' 2
    if (!(Test-Path -LiteralPath $recovery -PathType Leaf)) { throw 'Setup removed an existing staging directory.' }
    Remove-Item -LiteralPath $recovery
    Remove-Item -LiteralPath $stage
    Check-Installation $oldHash $oldVersion
    $checks.Add('left an existing staging directory and its contents alone')

    # Recreate the marker, payload name and Start menu entry used before the rename.
    $legacyApp = Join-Path $install 'ccmp-native-preview.exe'
    Move-Item -LiteralPath $app -Destination $legacyApp
    $markerText = [IO.File]::ReadAllText($marker) -replace '(?im)^Executable=.*\r?\n?', ''
    [IO.File]::WriteAllText($marker, $markerText, [Text.Encoding]::Unicode)
    if ($WithRegistration) {
        $legacyShortcut = Join-Path $programs 'CodeComparison Native Preview.lnk'
        Move-Item -LiteralPath $shortcut -Destination $legacyShortcut
        Get-InstallShortcut $legacyShortcut -NewTarget $legacyApp
        $key = $registry.OpenSubKey($registrationKey, $true)
        try {
            $key.SetValue('DisplayName', 'CodeComparison Native Preview')
            $key.SetValue('DisplayIcon', ('"{0}",0' -f $legacyApp))
        } finally { $key.Dispose() }
    }
    Set-Content -LiteralPath $app -Value 'user file at new executable path'
    $collisionHash = (Get-FileHash $app).Hash
    Expect-Exit $setupB '/S' 2
    if ((Get-FileHash $app).Hash -ne $collisionHash -or (Get-FileHash $legacyApp).Hash -ne $oldHash) {
        throw 'Legacy migration changed a file after detecting a name collision.'
    }
    Remove-Item -LiteralPath $app
    Expect-Exit $setupB '/S' 0
    Check-Installation $newHash $newVersion
    Expect-Exit $setupA '/S' 2
    Check-Installation $newHash $newVersion
    if ((Test-Path -LiteralPath $legacyApp) -or ($WithRegistration -and (Test-Path -LiteralPath $legacyShortcut))) {
        throw 'Legacy program or shortcut was left behind after upgrade.'
    }
    $checks.Add('migrated the legacy executable and shortcut, protected name collisions and refused downgrade')

    $versionLog = Join-Path $qaRoot 'installed-version.txt'
    if ((Invoke-Hidden $app '--version' $versionLog) -ne 0 -or
        (Get-Content -LiteralPath $versionLog -Raw).Trim() -ne "Compare $newVersion") {
        throw 'The installed program did not return its expected version.'
    }
    $checks.Add('started the installed executable in its windowless version mode')

    & python (Join-Path $PSScriptRoot 'windows-launch-unicode.py') $app | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Installed executable failed Windows launch argument checks.' }
    $checks.Add('rejected malformed UTF-16 comparison paths and labels before opening a workspace')

    if ($WithMergeProbe) {
        $mergeDir = Join-Path $qaRoot 'installed-merge'
        & python -B (Join-Path $PSScriptRoot 'native-merge.py') --executable $app --output $mergeDir | Out-Host
        if ($LASTEXITCODE -ne 0) { throw 'Installed workbench failed the background merge probe.' }
        $merge = Get-Content -LiteralPath (Join-Path $mergeDir 'result.json') -Raw | ConvertFrom-Json
        if ($merge.binary_sha256 -ine $newHash -or !$merge.checks.exact_saved_bytes -or
            !$merge.settings_preserved -or !$merge.normal_exit -or !$merge.job_reclaimed) {
            throw 'Installed workbench evidence did not match the upgraded executable or expected merge result.'
        }
        $checks.Add('opened three files via a second installed process, applied merge edits and verified saved bytes')
    }

    # A copy plus _?= waits for the uninstaller without locking the original.
    $uninstallRunner = Join-Path $qaRoot 'run-uninstaller.exe'
    Copy-Item -LiteralPath $uninstaller -Destination $uninstallRunner
    # NSIS validates _?= before its script starts, so use an existing decoy.
    $null = New-Item -ItemType Directory -Path $decoy
    $decoyFile = Join-Path $decoy 'keep.txt'
    Set-Content -LiteralPath $decoyFile -Value 'uninstall must leave this directory alone'
    $decoyHash = (Get-FileHash -LiteralPath $decoyFile).Hash
    $lock = Open-TestLock $app
    try {
        Expect-Exit $uninstallRunner "/S _?=$decoy" 2
    } finally {
        $lock.Dispose()
    }
    Check-Installation $newHash $newVersion $true
    if ($WithRegistration) {
        $shortcutHash = (Get-FileHash -LiteralPath $shortcut).Hash
        $lock = Open-TestLock $shortcut
        try {
            Expect-Exit $uninstallRunner "/S _?=$decoy" 2
        } finally {
            $lock.Dispose()
        }
        Check-Installation $newHash $newVersion $true
        if ((Get-FileHash -LiteralPath $shortcut).Hash -ne $shortcutHash) {
            throw 'Rollback changed the installed shortcut.'
        }
        $checks.Add('kept the installation and registration when the shortcut was locked')
    }
    Expect-Exit $uninstallRunner "/S _?=$decoy" 0
    foreach ($path in @($app, $marker, $uninstaller, $stage)) {
        if (Test-Path -LiteralPath $path) { throw "Unexpected path after uninstall: $path" }
    }
    if ((Get-FileHash -LiteralPath $decoyFile).Hash -ne $decoyHash -or
        @(Get-ChildItem -LiteralPath $decoy -Force).Count -ne 1) {
        throw 'The isolated uninstaller followed a path override.'
    }
    if ((Get-FileHash -LiteralPath $notes).Hash -ne $notesHash -or
        (Get-FileHash -LiteralPath $settings).Hash -ne $settingsHash) {
        throw 'Upgrade or uninstall modified user files.'
    }
    $checks.Add('refused uninstall while the executable was locked, then removed only owned files')
    if ($WithRegistration) {
        Check-Registration
        if (Get-ChildItem -LiteralPath $programs -Force | Select-Object -First 1) {
            throw 'The Start menu directory retained installation files.'
        }
        $checks.Add('checked application registration and the shortcut through install, upgrade and uninstall')
    }

    if ((Get-NativeSettingsHash $userSettings) -cne $initialSettingsHash) {
        throw 'The ordinary native settings file changed during the installation test.'
    }
    $result = Join-Path $qaRoot 'result.json'
    [pscustomobject]@{
        isolation = if ($WithRegistration) {
            'fixed workspace paths and a unique temporary HKCU key'
        } else {
            'fixed workspace directory; no Windows Sandbox, registry writes or shortcuts'
        }
        current_version = $newVersion
        previous_payload_sha256 = $oldHash
        current_payload_sha256 = $newHash
        checks = $checks.ToArray()
        user_files_preserved = $true
        regular_settings_verified = $true
        regular_settings_existed = $null -ne $initialSettingsHash
    } | ConvertTo-Json | Set-Content -LiteralPath $result -Encoding UTF8
    Write-Output $result
} finally {
    if ($registry) {
        try {
            $registry.DeleteSubKey($registrationKey, $false)
        } finally {
            $registry.Dispose()
        }
    }
}
