# Verifies the self-contained, unpackaged publish of the WinUI 3 Host window.
#
# This is the automated part of ticket #24's acceptance criteria: it checks the
# artifact that a clean machine would receive (self-contained .NET and Windows
# App SDK, unpackaged, x64, per-monitor DPI aware, asInvoker) rather than the
# XAML tree. Run it after `scripts/publish.ps1`.
#
# Exit code 0 means every assertion passed.

[CmdletBinding()]
param(
    [string]$PublishDir = (Join-Path $PSScriptRoot '..\artifacts\publish\win-x64'),
    [string]$ProjectDir = (Join-Path $PSScriptRoot '..\Wandpad.HostWindow')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$failures = [System.Collections.Generic.List[string]]::new()

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        Write-Host "  PASS  $Message"
    } else {
        Write-Host "  FAIL  $Message" -ForegroundColor Red
        $failures.Add($Message)
    }
}

function Get-ProjectProperty {
    param([xml]$Project, [string]$Name)
    $node = $Project.Project.PropertyGroup.ChildNodes |
        Where-Object { $_.NodeType -eq 'Element' -and $_.LocalName -eq $Name } |
        Select-Object -First 1
    if ($null -eq $node) { return $null }
    return $node.InnerText.Trim()
}

Write-Host "Source configuration ($ProjectDir)"
$projectPath = Join-Path $ProjectDir 'Wandpad.HostWindow.csproj'
Assert-True (Test-Path -LiteralPath $projectPath) 'project file exists'

if (Test-Path -LiteralPath $projectPath) {
    $project = [xml](Get-Content -LiteralPath $projectPath -Raw)
    $properties = @{
        'OutputType'                 = 'WinExe'
        'TargetFramework'            = 'net10.0-windows10.0.26100.0'
        'TargetPlatformMinVersion'   = '10.0.17763.0'
        'WindowsPackageType'         = 'None'
        'EnableMsixTooling'          = 'true'
        'WindowsAppSDKSelfContained' = 'true'
        'SelfContained'              = 'true'
        'RuntimeIdentifier'          = 'win-x64'
        'PublishTrimmed'             = 'false'
    }
    foreach ($name in $properties.Keys) {
        $actual = Get-ProjectProperty -Project $project -Name $name
        Assert-True ($actual -eq $properties[$name]) "$name is $($properties[$name]) (actual: '$actual')"
    }

    $packageVersions = @{}
    $references = $project.SelectNodes("/*[local-name()='Project']/*[local-name()='ItemGroup']/*[local-name()='PackageReference']")
    foreach ($reference in $references) {
        if ($null -ne $reference.Include) {
            $packageVersions[$reference.Include] = $reference.Version
        }
    }
    Assert-True $packageVersions.ContainsKey('Microsoft.WindowsAppSDK.WinUI') 'Microsoft.WindowsAppSDK.WinUI is pinned'
    Assert-True $packageVersions.ContainsKey('Microsoft.WindowsAppSDK.Runtime') 'Microsoft.WindowsAppSDK.Runtime is pinned'
    Assert-True (-not $packageVersions.ContainsKey('Microsoft.WindowsAppSDK')) 'does not use the bloated Windows App SDK metapackage'
    Assert-True $packageVersions.ContainsKey('Microsoft.Windows.SDK.BuildTools') 'Microsoft.Windows.SDK.BuildTools is pinned'
    Assert-True (-not $packageVersions.ContainsKey('Microsoft.Windows.SDK.BuildTools.WinApp')) 'no packaged-app run support package'
    $winuiVersion = $packageVersions['Microsoft.WindowsAppSDK.WinUI']
    $runtimeVersion = $packageVersions['Microsoft.WindowsAppSDK.Runtime']
    Assert-True ($winuiVersion -eq $runtimeVersion) "WinUI and runtime package versions match (WinUI $winuiVersion, runtime $runtimeVersion)"
}

$manifestPath = Join-Path $ProjectDir 'app.manifest'
Assert-True (Test-Path -LiteralPath $manifestPath) 'app.manifest exists'
if (Test-Path -LiteralPath $manifestPath) {
    [xml]$manifest = Get-Content -LiteralPath $manifestPath -Raw
    $dpi = $manifest.SelectSingleNode("//*[local-name()='dpiAwareness']")
    Assert-True ($null -ne $dpi -and $dpi.InnerText -eq 'PerMonitorV2') 'manifest declares PerMonitorV2 DPI awareness'

    $level = $manifest.SelectSingleNode("//*[local-name()='requestedExecutionLevel']")
    Assert-True ($null -ne $level -and $level.level -eq 'asInvoker') 'manifest requests asInvoker (no elevation)'
}

Write-Host "Published artifact ($PublishDir)"
Assert-True (Test-Path -LiteralPath $PublishDir) 'publish folder exists'

$exePath = Join-Path $PublishDir 'Wandpad.HostWindow.exe'
if (Test-Path -LiteralPath $PublishDir) {
    Assert-True (Test-Path -LiteralPath $exePath) 'Wandpad.HostWindow.exe exists'
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'Wandpad.HostWindow.pri')) 'WinUI app PRI exists'

    # Self-contained .NET: the runtime travels next to the app.
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'coreclr.dll')) 'self-contained .NET runtime (coreclr.dll)'
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'hostfxr.dll')) 'self-contained .NET hostfxr.dll'
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'System.Private.CoreLib.dll')) 'self-contained System.Private.CoreLib.dll'

    # Self-contained Windows App SDK: WinUI and the runtime travel next to the app.
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'Microsoft.ui.xaml.dll')) 'self-contained Windows App SDK (Microsoft.ui.xaml.dll)'
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'Microsoft.WindowsAppRuntime.dll')) 'self-contained Windows App SDK runtime'
    Assert-True (Test-Path -LiteralPath (Join-Path $PublishDir 'Microsoft.WindowsAppRuntime.pri')) 'Windows App SDK resource payload'

    $runtimeConfigPath = Join-Path $PublishDir 'Wandpad.HostWindow.runtimeconfig.json'
    Assert-True (Test-Path -LiteralPath $runtimeConfigPath) 'runtimeconfig.json exists'
    if (Test-Path -LiteralPath $runtimeConfigPath) {
        $runtimeConfig = Get-Content -LiteralPath $runtimeConfigPath -Raw | ConvertFrom-Json
        $runtimeProperties = $runtimeConfig.runtimeOptions.PSObject.Properties
        Assert-True ($null -ne $runtimeProperties['includedFrameworks']) 'runtimeconfig declares included frameworks (self-contained)'
        Assert-True ($null -eq $runtimeProperties['framework']) 'runtimeconfig does not depend on a shared framework'
    }

    $depsPath = Join-Path $PublishDir 'Wandpad.HostWindow.deps.json'
    Assert-True (Test-Path -LiteralPath $depsPath) 'deps.json exists'

    # Unpackaged: no MSIX identity beside the exe.
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $PublishDir 'AppxManifest.xml'))) 'no AppxManifest.xml (unpackaged)'

    $files = Get-ChildItem -LiteralPath $PublishDir -File -Recurse
    $bytes = ($files | Measure-Object -Property Length -Sum).Sum
    Write-Host ("  INFO  {0:N0} files, {1:N1} MB published" -f $files.Count, ($bytes / 1MB))
    Assert-True ($bytes -gt 20MB) 'published payload contains both runtimes'
}

Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host "$($failures.Count) assertion(s) failed." -ForegroundColor Red
    exit 1
}

Write-Host 'All published-artifact assertions passed.' -ForegroundColor Green
exit 0
