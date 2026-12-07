# Publishes the Host window as an unpackaged, self-contained win-x64 payload.
#
# Canonical publish settings for ticket #24 live here and in README.md. The
# publish folder is not committed (windows/ui/artifacts/ is ignored).

[CmdletBinding()]
param(
    [string]$Configuration = 'Release',
    [string]$Runtime = 'win-x64',
    [string]$OutputDir = (Join-Path $PSScriptRoot '..\artifacts\publish\win-x64'),
    [switch]$SkipVerify
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$project = Join-Path $PSScriptRoot '..\Wandpad.HostWindow\Wandpad.HostWindow.csproj'
$output = [System.IO.Path]::GetFullPath($OutputDir)

if (Test-Path -LiteralPath $output) {
    Remove-Item -LiteralPath $output -Recurse -Force
}
New-Item -ItemType Directory -Path $output -Force | Out-Null

dotnet publish $project `
    -c $Configuration `
    -r $Runtime `
    --self-contained true `
    -p:WindowsPackageType=None `
    -p:WindowsAppSDKSelfContained=true `
    -p:PublishTrimmed=false `
    -p:PublishSingleFile=false `
    -p:PublishReadyToRun=true `
    -o $output

if ($LASTEXITCODE -ne 0) {
    Write-Error "dotnet publish failed with exit code $LASTEXITCODE"
    exit $LASTEXITCODE
}

$files = Get-ChildItem -LiteralPath $output -File -Recurse
$bytes = ($files | Measure-Object -Property Length -Sum).Sum
Write-Host ''
Write-Host ("Published to {0}" -f $output)
Write-Host ("{0:N0} files, {1:N1} MB" -f $files.Count, ($bytes / 1MB))

if (-not $SkipVerify) {
    & (Join-Path $PSScriptRoot '..\tests\Test-PublishedApp.ps1') -PublishDir $output
    exit $LASTEXITCODE
}
