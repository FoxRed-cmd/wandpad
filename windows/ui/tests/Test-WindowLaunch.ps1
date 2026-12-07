# Verifies that the published app actually opens a WinUI window on this machine.
#
# This is the runtime half of ticket #24's automated checks: the window exists,
# has the expected title, is PerMonitorV2 DPI aware, has a system backdrop set,
# and the process is not elevated. It cannot replace the clean-VM manual check;
# see README.md for what still needs a human.

[CmdletBinding()]
param(
    [string]$PublishDir = (Join-Path $PSScriptRoot '..\artifacts\publish\win-x64'),
    [int]$TimeoutSeconds = 20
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

Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class WindowProbe
{
    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    public static extern IntPtr GetWindowDpiAwarenessContext(IntPtr hwnd);

    [DllImport("user32.dll")]
    public static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hwnd);

    public static bool IsPerMonitorV2(IntPtr hwnd)
    {
        IntPtr context = GetWindowDpiAwarenessContext(hwnd);
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = (HANDLE)-4.
        return AreDpiAwarenessContextsEqual(context, new IntPtr(-4));
    }
}
'@

$exe = Join-Path ([System.IO.Path]::GetFullPath($PublishDir)) 'Wandpad.HostWindow.exe'
Assert-True (Test-Path -LiteralPath $exe) 'published executable exists'
if (-not (Test-Path -LiteralPath $exe)) {
    Write-Host "$($failures.Count) assertion(s) failed." -ForegroundColor Red
    exit 1
}

$probePath = Join-Path ([System.IO.Path]::GetTempPath()) ("wandpad-hostwindow-probe-{0}.json" -f [guid]::NewGuid())
$previousProbe = $env:WANDPAD_HOSTWINDOW_PROBE
$env:WANDPAD_HOSTWINDOW_PROBE = $probePath

$process = Start-Process -FilePath $exe -PassThru
try {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline -and $process.MainWindowHandle -eq [IntPtr]::Zero) {
        Start-Sleep -Milliseconds 250
        $process.Refresh()
        if ($process.HasExited) { break }
    }

    Assert-True (-not $process.HasExited) 'process is still running'
    if ($process.HasExited) {
        Write-Host "  INFO  exit code: $($process.ExitCode)"
    } else {
        $hwnd = $process.MainWindowHandle
        Assert-True ($hwnd -ne [IntPtr]::Zero) 'window handle exists'
        Assert-True ($process.MainWindowTitle -eq 'Wandpad') "window title is Wandpad (actual: '$($process.MainWindowTitle)')"
        Assert-True ([WindowProbe]::IsWindowVisible($hwnd)) 'window is visible'
        Assert-True ([WindowProbe]::IsPerMonitorV2($hwnd)) 'window runs PerMonitorV2 DPI aware'

        $dpi = [WindowProbe]::GetDpiForWindow($hwnd)
        Assert-True ($dpi -ge 96) "window reports a DPI (actual: $dpi)"

        Assert-True (Test-Path -LiteralPath $probePath) 'startup probe was written'
        if (Test-Path -LiteralPath $probePath) {
            $probe = Get-Content -LiteralPath $probePath -Raw | ConvertFrom-Json
            Write-Host ("  INFO  probe: {0}" -f ($probe | ConvertTo-Json -Compress))

            $isWindows11 = [System.Environment]::OSVersion.Version.Build -ge 22000
            if ($isWindows11) {
                Assert-True ($probe.micaSupported) 'Windows 11 reports Mica as supported'
                Assert-True ($probe.systemBackdrop -eq 'Microsoft.UI.Xaml.Media.MicaBackdrop') "window uses MicaBackdrop (actual: '$($probe.systemBackdrop)')"
                Assert-True ($null -eq $probe.rootBackground) 'Mica window leaves the root transparent'
            } else {
                Assert-True (-not $probe.systemBackdrop) 'Windows 10 falls back to the solid page background'
            }

            $appsLight = (Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize').AppsUseLightTheme
            $expectedTheme = if ($appsLight -eq 1) { 'Light' } else { 'Dark' }
            Assert-True ($probe.actualTheme -eq $expectedTheme) "window follows the system theme (expected $expectedTheme, actual $($probe.actualTheme))"

            Assert-True ($probe.accent -match '^#[0-9A-F]{6}$') "window reads the system accent colour (actual: $($probe.accent))"
            Assert-True ($probe.dpi -eq $dpi) "probe DPI matches the window (probe $($probe.dpi), window $dpi)"
            Assert-True ($probe.windowWidth -eq [math]::Round(980 * $dpi / 96)) "initial width is DPI-scaled (actual: $($probe.windowWidth))"
            Assert-True ($probe.windowHeight -eq [math]::Round(720 * $dpi / 96)) "initial height is DPI-scaled (actual: $($probe.windowHeight))"
        }

        $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [System.Security.Principal.WindowsPrincipal]::new($identity)
        Assert-True (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) 'started without elevation'
    }
}
finally {
    if (-not $process.HasExited) {
        $null = $process.CloseMainWindow()
        if (-not $process.WaitForExit(5000)) {
            $process.Kill()
        }
    }
    $env:WANDPAD_HOSTWINDOW_PROBE = $previousProbe
    Remove-Item -LiteralPath $probePath -Force -ErrorAction SilentlyContinue
}

Write-Host 'Fallback path (the Windows 10 branch, forced on this machine)'
$fallbackProbePath = Join-Path ([System.IO.Path]::GetTempPath()) ("wandpad-hostwindow-fallback-{0}.json" -f [guid]::NewGuid())
$previousForce = $env:WANDPAD_HOSTWINDOW_FORCE_NO_MICA
$previousProbe = $env:WANDPAD_HOSTWINDOW_PROBE
$env:WANDPAD_HOSTWINDOW_FORCE_NO_MICA = '1'
$env:WANDPAD_HOSTWINDOW_PROBE = $fallbackProbePath
$fallbackProcess = Start-Process -FilePath $exe -PassThru
try {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline -and $fallbackProcess.MainWindowHandle -eq [IntPtr]::Zero) {
        Start-Sleep -Milliseconds 250
        $fallbackProcess.Refresh()
        if ($fallbackProcess.HasExited) { break }
    }

    Assert-True (-not $fallbackProcess.HasExited) 'fallback process is still running'
    Assert-True (Test-Path -LiteralPath $fallbackProbePath) 'fallback startup probe was written'
    if (Test-Path -LiteralPath $fallbackProbePath) {
        $fallback = Get-Content -LiteralPath $fallbackProbePath -Raw | ConvertFrom-Json
        Write-Host ("  INFO  fallback probe: {0}" -f ($fallback | ConvertTo-Json -Compress))
        Assert-True ($fallback.forcedFallback) 'fallback path was forced'
        Assert-True ($null -eq $fallback.systemBackdrop) 'fallback does not set a system backdrop'
        Assert-True ($fallback.rootBackground -match 'SolidColorBrush') 'fallback paints the solid system page colour'
    }
}
finally {
    if (-not $fallbackProcess.HasExited) {
        $null = $fallbackProcess.CloseMainWindow()
        if (-not $fallbackProcess.WaitForExit(5000)) {
            $fallbackProcess.Kill()
        }
    }
    $env:WANDPAD_HOSTWINDOW_FORCE_NO_MICA = $previousForce
    $env:WANDPAD_HOSTWINDOW_PROBE = $previousProbe
    Remove-Item -LiteralPath $fallbackProbePath -Force -ErrorAction SilentlyContinue
}

Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host "$($failures.Count) assertion(s) failed." -ForegroundColor Red
    exit 1
}

Write-Host 'All window-launch assertions passed.' -ForegroundColor Green
exit 0
