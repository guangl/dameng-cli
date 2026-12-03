#Requires -Version 7.0
param(
    [Parameter(Mandatory)]
    [string] $ManagerPath
)

$ErrorActionPreference = 'Stop'
$installer = Join-Path $PSScriptRoot '../docs/install.ps1'
$manager = (Resolve-Path -LiteralPath $ManagerPath).Path
$originalDigest = (Get-FileHash -LiteralPath $manager -Algorithm SHA256).Hash.ToLowerInvariant()
$expectedApi = 'https://api.github.com/repos/guangl/dameng-cli/releases'
$fixtureAsset = @{ name = 'dm-x86_64-pc-windows-msvc.exe'; digest = "sha256:$originalDigest"; id = 123 }
$fixtureRelease = @{ tag_name = 'v1.2.3'; assets = @($fixtureAsset) }
$expectedEndpoint = 'latest'
$corruptDownload = $false

# Substitute only the HTTP calls. The installer probes and installs the actual release executable.
function Invoke-RestMethod($Uri, $Headers, $TimeoutSec) {
    if ($Uri -ne "$expectedApi/$expectedEndpoint" -or $Headers.Accept -ne 'application/vnd.github+json') {
        throw "Unexpected metadata request: $Uri"
    }
    $fixtureRelease
}
function Invoke-WebRequest($Uri, $Headers, $OutFile, $TimeoutSec) {
    if ($Uri -ne "$expectedApi/assets/123" -or $Headers.Accept -ne 'application/octet-stream') {
        throw "Unexpected asset request: $Uri"
    }
    [IO.File]::Copy($manager, $OutFile)
    if ($corruptDownload) { [IO.File]::AppendAllText($OutFile, 'damaged') }
}

$testDir = Join-Path ([IO.Path]::GetTempPath()) ('dm-installer-' + [guid]::NewGuid().ToString('N'))
$binDir = Join-Path $testDir "含 空格和'引号"
$installed = Join-Path $binDir 'dm.exe'
$originalPath = $env:PATH
Set-Alias -Name dm -Value Get-Date -Scope Local
try {
    & $installer -BinDir $binDir
    if ((Get-Command dm.exe -CommandType Application | Select-Object -First 1 -ExpandProperty Source) -ne $installed) {
        throw "The installed dm.exe is missing from Path: $installed"
    }
    if ((& dm.exe --version) -ne (& $manager --version) -or $LASTEXITCODE -ne 0) {
        throw 'Installed manager failed its version check.'
    }
    if ((Get-Alias dm).Definition -ne 'Get-Date') {
        throw 'The installer replaced an existing PowerShell alias.'
    }

    $expectedEndpoint = 'tags/v1.2.3'
    & $installer -BinDir $binDir -Version v1.2.3
    $corruptDownload = $true
    try {
        & $installer -BinDir $binDir -Version v1.2.3
        throw 'Installer accepted an invalid checksum.'
    } catch {
        if ($_.Exception.Message -notlike '*未通过 SHA-256 校验*') { throw }
    }
    $fixtureAsset.name = 'dm-x86_64-unknown-linux-gnu'
    try {
        & $installer -BinDir $binDir -Version v1.2.3
        throw 'Installer accepted a release without a Windows asset.'
    } catch {
        if ($_.Exception.Message -notlike '*缺少唯一的 Windows x64 发行文件*') { throw }
    }
    if ((Get-FileHash -LiteralPath $installed -Algorithm SHA256).Hash -ne $originalDigest) {
        throw 'A failed install changed the installed manager.'
    }
    if (@(Get-ChildItem -LiteralPath $binDir -Filter '.dm-install-*' -Force).Count -ne 0) {
        throw 'Installer failed to clean up its temporary downloads.'
    }
} finally {
    $env:PATH = $originalPath
    if ([IO.Directory]::Exists($testDir)) { [IO.Directory]::Delete($testDir, $true) }
}
Write-Output 'Windows manager installer tests passed.'
