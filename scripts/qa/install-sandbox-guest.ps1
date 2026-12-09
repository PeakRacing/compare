# Executed inside Windows Sandbox. All installed files and profile data are disposable.
$ErrorActionPreference = 'Stop'
$qaInstall = 'C:\CodeComparisonQA'
$qaFixture = 'C:\CodeComparisonFixtures'
$qaResult = 'C:\QA-Result\install.json'
$qaSteps = [Collections.Generic.List[object]]::new()
$qaLaunchChecks = [Collections.Generic.List[object]]::new()
$qaReport = [ordered]@{ Passed = $false; Steps = $qaSteps; WebView2 = $null; Launch = $qaLaunchChecks; InstalledHash = $null; Error = $null }
function Assert-QA($condition, [string]$label) {
    if (-not $condition) { throw $label }
    $qaSteps.Add($label)
}
function Install-QA([string]$installer) {
    $qaInstaller = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$qaInstall") -Wait -PassThru -WindowStyle Hidden
    Assert-QA ($qaInstaller.ExitCode -eq 0) ('Installer exited cleanly: ' + [IO.Path]::GetFileName($installer))
    Assert-QA (Test-Path -LiteralPath (Join-Path $qaInstall 'codecomparison.exe') -PathType Leaf) 'Installed executable exists'
}
function Test-Launch([string]$label, [int]$port) {
    $qaExe = Join-Path $qaInstall 'codecomparison.exe'
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$port --remote-debugging-address=127.0.0.1"
    $qaProc = Start-Process -FilePath $qaExe -ArgumentList @("$qaFixture\left.txt", "$qaFixture\right.txt") -WorkingDirectory $qaFixture -PassThru -WindowStyle Normal
    try {
        $qaReady = $false
        $qaLastProbe = 'No debugging target'
        for ($attempt = 0; $attempt -lt 90 -and -not $qaReady; $attempt += 1) {
            if ($qaProc.HasExited) {
                $qaLastProbe = "Process exited with status $($qaProc.ExitCode)"
                break
            }
            try {
                $qaRequest = [Net.WebRequest]::Create("http://127.0.0.1:$port/json/list")
                $qaRequest.Proxy = $null
                $qaRequest.Timeout = 1000
                $qaResponse = $qaRequest.GetResponse()
                try {
                    $qaReader = [IO.StreamReader]::new($qaResponse.GetResponseStream())
                    try { $qaTargets = ConvertFrom-Json -InputObject ($qaReader.ReadToEnd()) }
                    finally { $qaReader.Dispose() }
                } finally { $qaResponse.Dispose() }
                $qaReady = [bool](@($qaTargets) | Where-Object { $_.type -eq 'page' -and $_.url -match 'tauri' } | Select-Object -First 1)
                $qaLastProbe = ($qaTargets | ForEach-Object url) -join ', '
            } catch { $qaLastProbe = $_.Exception.Message }
            $qaProc.Refresh()
            if ($attempt -ge 9 -and $qaProc.MainWindowHandle -ne 0 -and $qaProc.MainWindowTitle -eq 'CodeComparison') { break }
            if (-not $qaReady) { Start-Sleep -Milliseconds 250 }
        }
        $qaProc.Refresh()
        $qaTitle = $qaProc.MainWindowTitle
        $qaLaunchChecks.Add(@{ Build = $label; WebView2Page = $qaReady; WindowTitle = $qaTitle; Probe = $qaLastProbe })
        Assert-QA ($qaReady -or ($qaProc.MainWindowHandle -ne 0 -and $qaTitle -eq 'CodeComparison')) ("Installed $label opened the app window")
    } finally {
        if (-not $qaProc.HasExited) {
            $qaProc.CloseMainWindow() | Out-Null
            if (-not $qaProc.WaitForExit(2500)) { Stop-Process -Id $qaProc.Id }
        }
    }
}
try {
    New-Item -ItemType Directory -Path $qaFixture | Out-Null
    Set-Content -LiteralPath "$qaFixture\left.txt" -Value 'fixture left' -Encoding UTF8
    Set-Content -LiteralPath "$qaFixture\right.txt" -Value 'fixture right' -Encoding UTF8
    $qaWebViewInstaller = 'C:\QA-Payload\webview2.exe'
    if (Test-Path -LiteralPath $qaWebViewInstaller) {
        $qaRuntimeInstall = Start-Process -FilePath $qaWebViewInstaller -ArgumentList @('/silent', '/install') -Wait -PassThru -WindowStyle Hidden
        Assert-QA ($qaRuntimeInstall.ExitCode -eq 0) 'Offline WebView2 prerequisite installed'
    }
    $qaReport.WebView2 = @(
        Get-Item -Path "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe" -ErrorAction SilentlyContinue |
            ForEach-Object { $_.VersionInfo.FileVersion }
    )

    Install-QA 'C:\QA-Payload\previous-setup.exe'
    Test-Launch 'previous build' 9371
    $qaProfile = Join-Path $env:APPDATA 'dev.codecomparison.app'
    New-Item -ItemType Directory -Path $qaProfile -Force | Out-Null
    $qaSettings = Join-Path $qaProfile 'qa-settings-sentinel.txt'
    Set-Content -LiteralPath $qaSettings -Value 'keep settings' -Encoding UTF8
    $qaWindowState = Join-Path $qaProfile '.window-state.json'
    Assert-QA (Test-Path -LiteralPath $qaWindowState) 'Previous build saved its window settings'
    $qaWindowHash = (Get-FileHash -LiteralPath $qaWindowState).Hash
    Install-QA 'C:\QA-Payload\candidate-setup.exe'
    $qaReport.InstalledHash = (Get-FileHash -LiteralPath (Join-Path $qaInstall 'codecomparison.exe')).Hash
    $qaExpected = (Get-Content -Raw -LiteralPath 'C:\QA-Payload\expected-install.sha256').Trim()
    Assert-QA ($qaReport.InstalledHash -eq $qaExpected) 'Upgrade installed the exact candidate NSIS payload'
    Assert-QA ((Get-Content -Raw -LiteralPath $qaSettings).Trim() -eq 'keep settings') 'Upgrade kept app configuration'
    Assert-QA ((Get-FileHash -LiteralPath $qaWindowState).Hash -eq $qaWindowHash) 'Upgrade preserved the real window settings file'
    Test-Launch 'candidate build' 9372

    $qaUninstall = Start-Process -FilePath (Join-Path $qaInstall 'uninstall.exe') -ArgumentList '/S' -Wait -PassThru -WindowStyle Hidden
    Assert-QA ($qaUninstall.ExitCode -eq 0) 'Uninstaller exited cleanly'
    Assert-QA (-not (Test-Path -LiteralPath (Join-Path $qaInstall 'codecomparison.exe'))) 'Uninstall removed the application'
    Assert-QA ((Get-Content -Raw -LiteralPath "$qaFixture\left.txt").Trim() -eq 'fixture left') 'User file survived uninstall'
    Assert-QA ((Get-Content -Raw -LiteralPath $qaSettings).Trim() -eq 'keep settings') 'Uninstall kept user settings'
    Assert-QA (Test-Path -LiteralPath $qaWindowState) 'Uninstall kept the window settings file'
    $qaReport.Passed = $true
} catch {
    $qaReport.Error = $_.Exception.Message
} finally {
    $qaReport | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $qaResult -Encoding UTF8
}
if (Test-Path -LiteralPath 'C:\QA-Payload\interactive.txt') {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = ''
    $qaPortable = Join-Path $qaFixture 'codecomparison.exe'
    Copy-Item -LiteralPath 'C:\QA-Payload\codecomparison.exe' -Destination $qaPortable
    Start-Process -FilePath $qaPortable -WorkingDirectory $qaFixture -WindowStyle Normal
    Start-Process -FilePath 'explorer.exe' -ArgumentList $qaFixture -WindowStyle Normal
}
