# Launches the published Host window for a manual look.
#
#   1. pwsh -File windows/ui/scripts/publish.ps1
#   2. pwsh -File windows/ui/scripts/run-published.ps1
#
# This deliberately runs the published folder, not bin/Debug, so the manual
# check proves the same files the installer will carry.

[CmdletBinding()]
param(
    [string]$PublishDir = (Join-Path $PSScriptRoot '..\artifacts\publish\win-x64')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$exe = Join-Path ([System.IO.Path]::GetFullPath($PublishDir)) 'Wandpad.HostWindow.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "Published app not found at $exe. Run scripts/publish.ps1 first."
}

Write-Host "Starting $exe"
Start-Process -FilePath $exe
