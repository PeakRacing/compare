param(
    [Parameter(Mandatory)][string]$PreviousInstaller,
    [Parameter(Mandatory)][string]$CandidateInstaller,
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$SevenZip = '7z.exe',
    [string]$WebView2OfflineInstaller,
    [switch]$Interactive
)

$ErrorActionPreference = 'Stop'
$qaWork = (New-Item -ItemType Directory -Path $WorkDirectory -Force).FullName
$qaPayload = (New-Item -ItemType Directory -Path (Join-Path $qaWork 'payload') -Force).FullName
$qaResult = (New-Item -ItemType Directory -Path (Join-Path $qaWork 'result') -Force).FullName
if (Test-Path -LiteralPath (Join-Path $qaResult 'install.json')) { throw 'Use a fresh QA work directory.' }
Copy-Item -LiteralPath $PreviousInstaller -Destination (Join-Path $qaPayload 'previous-setup.exe')
Copy-Item -LiteralPath $CandidateInstaller -Destination (Join-Path $qaPayload 'candidate-setup.exe')
Copy-Item -LiteralPath $Executable -Destination (Join-Path $qaPayload 'codecomparison.exe')
# Tauri writes different PE bundle markers for the installer payload and
# portable executable. Verify the installed file against the actual payload.
$qaEmbedded = (New-Item -ItemType Directory -Path (Join-Path $qaWork 'nsis-payload') -Force).FullName
$qaArchive = Join-Path $qaPayload 'candidate-setup.exe'
& $SevenZip x $qaArchive 'codecomparison.exe' "-o$qaEmbedded" '-y' | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not extract the candidate NSIS payload.' }
(Get-FileHash -LiteralPath (Join-Path $qaEmbedded 'codecomparison.exe')).Hash |
    Set-Content -LiteralPath (Join-Path $qaPayload 'expected-install.sha256') -Encoding ASCII
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'install-sandbox-guest.ps1') -Destination $qaPayload
if ($WebView2OfflineInstaller) {
    $qaSignature = Get-AuthenticodeSignature -LiteralPath $WebView2OfflineInstaller
    if ($qaSignature.Status -ne 'Valid' -or $qaSignature.SignerCertificate.Subject -notmatch 'CN=Microsoft Corporation') {
        throw 'Use a Microsoft-signed WebView2 offline installer.'
    }
    Copy-Item -LiteralPath $WebView2OfflineInstaller -Destination (Join-Path $qaPayload 'webview2.exe')
}
if ($Interactive) { Set-Content -LiteralPath (Join-Path $qaPayload 'interactive.txt') -Value 'Prepare desktop fixture' }
$qaEscapedPayload = [Security.SecurityElement]::Escape($qaPayload)
$qaEscapedResult = [Security.SecurityElement]::Escape($qaResult)
$qaConfig = Join-Path $qaWork 'test.wsb'
@"
<Configuration>
    <Networking>Disable</Networking>
    <ClipboardRedirection>Disable</ClipboardRedirection>
    <MappedFolders>
        <MappedFolder><HostFolder>$qaEscapedPayload</HostFolder><SandboxFolder>C:\QA-Payload</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
        <MappedFolder><HostFolder>$qaEscapedResult</HostFolder><SandboxFolder>C:\QA-Result</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
    </MappedFolders>
    <LogonCommand><Command>powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\QA-Payload\install-sandbox-guest.ps1</Command></LogonCommand>
</Configuration>
"@ | Set-Content -LiteralPath $qaConfig -Encoding UTF8
$qaWindowStyle = if ($Interactive) { 'Normal' } else { 'Hidden' }
Start-Process -FilePath (Get-Command WindowsSandbox.exe).Source -ArgumentList ('"' + $qaConfig + '"') -WindowStyle $qaWindowStyle
Write-Output (Join-Path $qaResult 'install.json')
