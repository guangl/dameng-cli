#Requires -Version 7.0
param([Parameter(Mandatory)][string]$ManagerPath)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$manager = (Resolve-Path -LiteralPath $ManagerPath).Path
$extension = [IO.Path]::GetExtension($manager)
$fixture = Join-Path $PSScriptRoot 'fixtures/windows_args.rs'
$stage = Join-Path ([IO.Path]::GetTempPath()) ("dm-smoke-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $stage | Out-Null
$previousPath = $env:PATH
$previousComplete = $env:DM_COMPLETE
$previousHome = $env:DAMENG_CLI_HOME
$previousEncoding = [Console]::OutputEncoding

try {
    # PowerShell decodes native stdout using the console encoding.
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $env:PATH = (Split-Path -Parent $manager) + [IO.Path]::PathSeparator + $env:PATH
    $env:DAMENG_CLI_HOME = Join-Path $stage "用户's dm home"
    $plugin = Join-Path $stage "参数 probe$extension"
    rustc --edition 2024 $fixture -o $plugin
    if ($LASTEXITCODE -ne 0) { throw 'Building the native plugin fixture failed.' }

    $env:DM_COMPLETE = 'powershell'
    $registration = dm | Out-String
    if ($LASTEXITCODE -ne 0) { throw 'Generating the PowerShell completer failed.' }
    Invoke-Expression $registration
    Remove-Item Env:\DM_COMPLETE -ErrorAction SilentlyContinue
    Push-Location -LiteralPath $stage
    try {
        $cases = @{
            'dm install sq' = 'sqllog2db'
            'dm install ' = '@guangl/sqllog2db'
            'dm install 参' = "'*参数 probe$extension'"
        }
        foreach ($line in $cases.Keys) {
            $suggestions = [System.Management.Automation.CommandCompletion]::CompleteInput($line, $line.Length, $null)
            if (!($suggestions.CompletionMatches.CompletionText -like $cases[$line])) {
                throw "PowerShell completion for '$line' is missing $($cases[$line])."
            }
        }
    }
    finally {
        Pop-Location
    }

    & $manager install $plugin
    if ($LASTEXITCODE -ne 0) { throw 'Installing the native plugin failed.' }
    $installed = & $manager show args --path
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $installed -PathType Leaf) -or [IO.Path]::GetExtension($installed) -cne $extension) {
        throw "Unexpected installed plugin path: $installed"
    }

    $arguments = @('含 空格', '--switch', "user's file")
    if ($PSNativeCommandArgumentPassing -in 'Standard', 'Windows') {
        $arguments += '', '含"引号', 'C:\path with spaces\'
    }
    $expected = @($arguments | ForEach-Object { "[$_]" })
    $actual = & $manager args @arguments
    if ($LASTEXITCODE -ne 0 -or ($actual -join "`n") -cne ($expected -join "`n")) {
        throw "The plugin received unexpected arguments: $actual"
    }
    & $manager run args --exit-test
    if ($LASTEXITCODE -ne 37) { throw "Expected plugin exit code 37, got $LASTEXITCODE." }

    $bundle = Join-Path $stage 'offline kit'
    & $manager export --bundle $bundle
    if ($LASTEXITCODE -ne 0) { throw 'Exporting an offline bundle failed.' }
    $offlineManager = Join-Path $bundle "dm$extension"
    $env:DAMENG_CLI_HOME = Join-Path $stage 'fresh home'
    & $offlineManager install --offline $bundle
    if ($LASTEXITCODE -ne 0) { throw 'Installing the offline bundle failed.' }
    $actual = & $offlineManager args restored
    if ($LASTEXITCODE -ne 0 -or $actual -cne '[restored]') { throw 'The restored plugin failed.' }
}
finally {
    [Console]::OutputEncoding = $previousEncoding
    $env:PATH = $previousPath
    $env:DM_COMPLETE = $previousComplete
    $env:DAMENG_CLI_HOME = $previousHome
    Remove-Item -LiteralPath $stage -Recurse -Force
}
