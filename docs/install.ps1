#Requires -Version 7.0
[CmdletBinding()]
param(
    [ValidatePattern('\A(?!\.{1,2}\z|-)[a-zA-Z0-9._+-]+\z')]
    [string] $Version,

    [ValidateNotNullOrEmpty()]
    [string] $BinDir = (Join-Path $HOME '.cargo/bin')
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw '此安装脚本需要 Windows x64 和 PowerShell 7。'
}

$api = 'https://api.github.com/repos/guangl/dameng-cli/releases'
$endpoint = if ($Version) { "tags/$([uri]::EscapeDataString($Version))" } else { 'latest' }
$release = Invoke-RestMethod -Uri "$api/$endpoint" -Headers @{ Accept = 'application/vnd.github+json' } -TimeoutSec 60
if ($Version -and $release.tag_name -cne $Version) {
    throw "GitHub 返回的标签与 $Version 不符。"
}
$assetName = 'dm-x86_64-pc-windows-msvc.exe'
$assets = @($release.assets | Where-Object name -CEQ $assetName)
if ($assets.Count -ne 1) {
    throw "$($release.tag_name) 缺少唯一的 Windows x64 发行文件 $assetName。"
}
$asset = $assets[0]
if ($asset.id -notmatch '\A[1-9][0-9]*\z' -or $asset.digest -cnotmatch '\Asha256:[0-9a-f]{64}\z') {
    throw 'GitHub Release 缺少有效的资源 ID 或 SHA-256 摘要。'
}
$expected = $asset.digest.Substring('sha256:'.Length)
$directory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BinDir)
[void][IO.Directory]::CreateDirectory($directory)
$destination = Join-Path $directory 'dm.exe'
$stage = Join-Path $directory ('.dm-install-' + [guid]::NewGuid().ToString('N') + '.exe')
try {
    Invoke-WebRequest -Uri "$api/assets/$($asset.id)" -Headers @{ Accept = 'application/octet-stream' } -OutFile $stage -TimeoutSec 300
    if ((Get-FileHash -LiteralPath $stage -Algorithm SHA256).Hash -ne $expected) {
        throw '下载的 dm.exe 未通过 SHA-256 校验。'
    }
    $reportedVersion = & $stage --version
    if ($LASTEXITCODE -ne 0) {
        throw "无法运行下载的 dm.exe（退出码 $LASTEXITCODE）。"
    }
    [IO.File]::Move($stage, $destination, $true)
} finally {
    [IO.File]::Delete($stage)
}

$current = Get-Command dm.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source
if ($current -ne $destination) {
    $env:PATH = "$directory$([IO.Path]::PathSeparator)$env:PATH"
}
Write-Output "已安装 $reportedVersion 到 $destination"
Write-Output "如需在新终端中运行 dm，请将 $directory 加入用户环境变量 Path。"
