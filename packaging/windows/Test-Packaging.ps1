# Verifies that the Windows installer carries both halves of the Host and that
# the identity, autostart, uninstall and silent-mode rules survive packaging.
#
# Run after a release Host build and a window publish:
#
#   cargo build --release -p wandpad
#   pwsh -File windows/ui/scripts/publish.ps1
#   pwsh -File packaging/windows/Test-Packaging.ps1 `
#       -InstallerPath packaging/windows/Wandpad-0.1.0-setup.exe
#
# The static half checks wandpad.nsi and set-aumid.ps1; the payload half checks
# that the window publish folder is self-contained; the optional installer half
# lists the built installer with 7-Zip and proves both executables and the .NET
# runtime are inside the archive. CI runs all three.
#
# Exit code 0 means every assertion passed.

[CmdletBinding()]
param(
    [string]$NsiPath = (Join-Path $PSScriptRoot 'wandpad.nsi'),
    [string]$PublishDir = (Join-Path $PSScriptRoot '..\..\windows\ui\artifacts\publish\win-x64'),
    [string]$InstallerPath,
    [switch]$AllowMissingPayload,
    [switch]$RequireSevenZip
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

function Assert-Match {
    param([string]$Text, [string]$Pattern, [string]$Message)
    Assert-True ([regex]::IsMatch($Text, $Pattern)) $Message
}

function Assert-NotMatch {
    param([string]$Text, [string]$Pattern, [string]$Message)
    Assert-True (-not [regex]::IsMatch($Text, $Pattern)) $Message
}

function Find-SevenZip {
    $command = Get-Command 7z -ErrorAction SilentlyContinue
    if ($null -ne $command) { return $command.Source }
    foreach ($candidate in @(
            (Join-Path $env:ProgramFiles '7-Zip\7z.exe'),
            (Join-Path ${env:ProgramFiles(x86)} '7-Zip\7z.exe'))) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) { return $candidate }
    }
    return $null
}

Write-Host "Installer script ($NsiPath)"
Assert-True (Test-Path -LiteralPath $NsiPath) 'wandpad.nsi exists'
if (-not (Test-Path -LiteralPath $NsiPath)) {
    Write-Host "$($failures.Count) assertion(s) failed." -ForegroundColor Red
    exit 1
}

$nsi = Get-Content -LiteralPath $NsiPath -Raw

# --- Per-user, no prerequisites, no download at install time ---------------
Assert-Match $nsi '(?m)^RequestExecutionLevel user\s*$' 'installs per user (RequestExecutionLevel user)'
Assert-NotMatch $nsi '(?m)^RequestExecutionLevel (admin|highest)' 'never requests elevation'
Assert-Match $nsi '(?m)^InstallDir "\$LOCALAPPDATA\\Programs\\Wandpad"\s*$' 'installs under the per-user Programs folder'
Assert-Match $nsi '(?m)^SetCompressor /SOLID lzma\s*$' 'compresses the payload with solid LZMA'
Assert-NotMatch $nsi '(?i)(NSISdl|inetc::|inetload::|inetc\.dll)' 'downloads nothing at install time'
Assert-Match $nsi '(?m)^!define PACKAGING "\$\{__FILEDIR__\}\\"\s*$' 'PACKAGING keeps the trailing backslash File needs'

# --- Both components -------------------------------------------------------
Assert-Match $nsi '(?m)^!define APP_EXE "wandpad\.exe"\s*$' 'the core executable is wandpad.exe'
Assert-Match $nsi '(?m)^!define WINDOW_EXE "Wandpad\.HostWindow\.exe"\s*$' 'the window executable is Wandpad.HostWindow.exe'
Assert-Match $nsi '(?m)^!define WINDOW_SUBDIR "window"\s*$' 'the window payload has its own folder'
Assert-Match $nsi 'File\s+"\$\{SRCDIR\}\\\$\{APP_EXE\}"' 'copies the core executable from SRCDIR'
Assert-Match $nsi 'File /r "\$\{WINDOWDIR\}\\?\*\.\*"' 'copies the whole self-contained window payload'
Assert-Match $nsi 'SetOutPath "\$INSTDIR\\\$\{WINDOW_SUBDIR\}"' 'places the payload in the window folder'
Assert-Match $nsi '!if /FileExists "\$\{WINDOWDIR\}\\Wandpad\.HostWindow\.exe"' 'fails the build loudly when the payload is missing'

$windowCopy = $nsi.IndexOf('File /r "${WINDOWDIR}')
$windowOut = $nsi.IndexOf('SetOutPath "$INSTDIR\${WINDOW_SUBDIR}"')
Assert-True ($windowOut -ge 0 -and $windowCopy -gt $windowOut) 'sets the window output folder before copying the payload'
Assert-Match $nsi 'RMDir /r "\$INSTDIR\\\$\{WINDOW_SUBDIR\}"' 'clears an older payload before an upgrade copies the new one'

# --- Toast identity and autostart stay on the core -------------------------
Assert-Match $nsi '(?m)^!define APP_ID "dev\.wandpad\.Host"\s*$' 'keeps the toast AppUserModelID'
Assert-Match $nsi '-TargetPath "\$INSTDIR\\\$\{APP_EXE\}"' 'stamps the shortcut at the core executable'
Assert-Match $nsi '-ShortcutPath "\$\{SHORTCUT\}"' 'passes the shortcut path to PowerShell unchanged'
Assert-Match $nsi '!insertmacro SetAumid "\$SMPROGRAMS\\Wandpad\\Wandpad\.lnk"' 'creates the Start Menu shortcut through the AUMID macro'
Assert-Match $nsi 'MUI_FINISHPAGE_RUN "\$INSTDIR\\\$\{APP_EXE\}"' 'the finish page starts the core, not the window'

$runValue = 'WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" ' + "'" + '"$INSTDIR\${APP_EXE}" --minimized' + "'"
$runCount = [regex]::Matches($nsi, [regex]::Escape($runValue)).Count
Assert-True ($runCount -eq 2) "both the fresh-install and upgrade paths write the exact Run value (found $runCount of 2)"
Assert-NotMatch $nsi 'Wandpad\.HostWindow\.exe" --minimized' 'the login Run value never points at the window'

$setAumid = Join-Path $PSScriptRoot 'set-aumid.ps1'
Assert-True (Test-Path -LiteralPath $setAumid) 'set-aumid.ps1 exists'
if (Test-Path -LiteralPath $setAumid) {
    $aumid = Get-Content -LiteralPath $setAumid -Raw
    Assert-Match $aumid '\$ShortcutPath' 'set-aumid.ps1 reads $ShortcutPath without expanding it'
    Assert-Match $aumid 'PKEY_AppUserModel_ID' 'set-aumid.ps1 writes the AppUserModelID property'
}

# --- Uninstall removes both halves, keeps user data by default -------------
Assert-Match $nsi 'Delete "\$INSTDIR\\\$\{APP_EXE\}"' 'uninstall removes the core executable'
Assert-Match $nsi 'RMDir /r "\$INSTDIR\\\$\{WINDOW_SUBDIR\}"' 'uninstall removes the whole window payload'
Assert-Match $nsi 'DeleteRegValue HKCU "\$\{RUN_KEY\}" "\$\{RUN_VALUE\}"' 'uninstall removes the login Run value'
Assert-Match $nsi '!insertmacro HostRunningGuard un\.CheckHostRunning un\.CheckWindowRunning' 'uninstall stops both processes'
Assert-Match $nsi '!insertmacro HostRunningGuard CheckHostRunning CheckWindowRunning' 'install stops both processes'
Assert-Match $nsi 'taskkill\.exe" /F /IM "\$\{imageName\}"' 'silent mode stops a running process'
Assert-Match $nsi 'SetErrorLevel 2\s*\r?\n\s*Abort' 'silent mode fails loudly when a binary stays locked'
Assert-Match $nsi 'MessageBox MB_YESNO\|MB_ICONQUESTION\|MB_DEFBUTTON2' 'uninstall still asks about saved Pairings'
Assert-Match $nsi '/SD IDNO' 'the Pairings question defaults to keeping them'
Assert-Match $nsi 'RMDir /r "\$APPDATA\\Wandpad"' 'the answered question can delete user data'

# --- Published window payload ---------------------------------------------
$payload = [System.IO.Path]::GetFullPath($PublishDir)
Write-Host "Window payload ($payload)"
if (-not (Test-Path -LiteralPath $payload)) {
    if ($AllowMissingPayload) {
        Write-Host "  SKIP  payload absent (AllowMissingPayload)" -ForegroundColor Yellow
    } else {
        Assert-True $false 'window payload exists (run windows/ui/scripts/publish.ps1)'
    }
} else {
    $windowExe = Join-Path $payload 'Wandpad.HostWindow.exe'
    Assert-True (Test-Path -LiteralPath $windowExe) 'Wandpad.HostWindow.exe is in the payload'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'Wandpad.HostWindow.Core.dll')) 'the window core library is in the payload'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'Wandpad.HostWindow.pri')) 'the WinUI app PRI is in the payload'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $payload 'wandpad.exe'))) 'the core is not duplicated inside the window payload'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $payload 'set-aumid.ps1'))) 'packaging files do not leak into the window payload'

    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'coreclr.dll')) 'self-contained .NET runtime (coreclr.dll)'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'hostfxr.dll')) 'self-contained .NET hostfxr.dll'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'System.Private.CoreLib.dll')) 'self-contained System.Private.CoreLib.dll'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'Microsoft.ui.xaml.dll')) 'self-contained WinUI (Microsoft.ui.xaml.dll)'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'Microsoft.WindowsAppRuntime.dll')) 'self-contained Windows App SDK runtime'
    Assert-True (Test-Path -LiteralPath (Join-Path $payload 'Microsoft.WindowsAppRuntime.pri')) 'Windows App SDK resources'

    $runtimeConfigPath = Join-Path $payload 'Wandpad.HostWindow.runtimeconfig.json'
    if (Test-Path -LiteralPath $runtimeConfigPath) {
        $runtimeConfig = Get-Content -LiteralPath $runtimeConfigPath -Raw | ConvertFrom-Json
        $runtimeProperties = $runtimeConfig.runtimeOptions.PSObject.Properties
        Assert-True ($null -ne $runtimeProperties['includedFrameworks']) 'runtimeconfig carries the .NET runtime (includedFrameworks)'
        Assert-True ($null -eq $runtimeProperties['framework']) 'runtimeconfig needs no installed shared framework'
    } else {
        Assert-True $false 'runtimeconfig.json is in the payload'
    }

    Assert-True (-not (Test-Path -LiteralPath (Join-Path $payload 'AppxManifest.xml'))) 'the payload stays unpackaged (no AppxManifest.xml)'

    $files = Get-ChildItem -LiteralPath $payload -File -Recurse
    $bytes = ($files | Measure-Object -Property Length -Sum).Sum
    Write-Host ("  INFO  {0:N0} files, {1:N1} MB payload" -f $files.Count, ($bytes / 1MB))
    Assert-True ($files.Count -gt 300) 'the payload carries the full WinUI and .NET file set'
    Assert-True ($bytes -gt 100MB) 'the payload contains both runtimes'
}

# --- The built installer ---------------------------------------------------
if ($InstallerPath) {
    $installer = [System.IO.Path]::GetFullPath($InstallerPath)
    Write-Host "Installer ($installer)"
    Assert-True (Test-Path -LiteralPath $installer) 'the installer exists'
    if (Test-Path -LiteralPath $installer) {
        $size = (Get-Item -LiteralPath $installer).Length
        Write-Host ("  INFO  {0:N1} MB compressed installer" -f ($size / 1MB))
        Assert-True ($size -gt 40MB) 'the installer is large enough to carry both components'

        $sevenZip = Find-SevenZip
        if ($null -eq $sevenZip) {
            if ($RequireSevenZip) {
                Assert-True $false '7-Zip is available to inspect the installer'
            } else {
                Write-Host '  WARN  7-Zip not found; the archive contents are a manual check' -ForegroundColor Yellow
            }
        } else {
            $listing = & $sevenZip l -ba $installer 2>&1 | Out-String
            Assert-True ($LASTEXITCODE -eq 0) '7-Zip lists the installer archive'
            Assert-Match $listing '(?m)(?:\\|\s)wandpad\.exe\s*$' 'the core executable is inside the installer'
            Assert-Match $listing '(?m)(?:\\|\s)Wandpad\.HostWindow\.exe\s*$' 'the window executable is inside the installer'
            Assert-Match $listing '(?m)(?:\\|\s)Wandpad\.HostWindow\.Core\.dll\s*$' 'the window core library is inside the installer'
            Assert-Match $listing '(?m)(?:\\|\s)coreclr\.dll\s*$' 'the self-contained .NET runtime is inside the installer'
            Assert-Match $listing '(?m)(?:\\|\s)set-aumid\.ps1\s*$' 'the toast identity helper is inside the installer'
            Assert-Match $listing '(?m)(?:^|\s)window\\Wandpad\.HostWindow\.exe\s*$' 'the window payload sits in the packaged window folder'
        }
    }
}

Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host "$($failures.Count) assertion(s) failed." -ForegroundColor Red
    exit 1
}

Write-Host 'All packaging assertions passed.' -ForegroundColor Green
exit 0
