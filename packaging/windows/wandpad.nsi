; Wandpad per-user installer for Windows 10/11.
;
; Build after `cargo build --release` and window publish. Run makensis from this
; directory (or pass this script by absolute path: NSIS resolves relative file
; references against the script's directory, not the caller's):
;
;   pwsh -File windows/ui/scripts/publish.ps1
;   cd packaging/windows
;   makensis /DVERSION=0.1.0 /DVI_VERSION=0.1.0.0 wandpad.nsi
;
; /DVERSION is the package version and may carry a prerelease suffix.
; /DVI_VERSION is the numeric MAJOR.MINOR.PATCH.0 that VIProductVersion and
; VIFileVersion require; it defaults to "${VERSION}.0", so a prerelease local
; build must pass it explicitly. CI derives it from the workspace version.
;
; CI passes /DSRCDIR (an absolute path to the release directory) and
; /DWINDOWDIR (an absolute path to the self-contained window publish folder),
; because its target directory is not the repository's default. See
; docs/windows.md for the behaviour this script implements.
;
; Design rules that the Host depends on:
;   * RequestExecutionLevel user: the installer must work without admin.
;   * Install under %LOCALAPPDATA%\Programs\Wandpad.
;   * The HKCU Run value must be exactly `"<exe>" --minimized`, the format
;     host/src/autostart.rs::windows_run_value writes.
;   * The Start Menu shortcut must carry AppUserModelID dev.wandpad.Host and
;     point at the core, because host/src/notify.rs uses that id for toasts.
;   * The window payload lives in $INSTDIR\window. host/src/window.rs looks
;     beside the core first and then in that folder, and the window's
;     CoreExecutable walks up one directory to find wandpad.exe.
;   * A fresh install seeds config.toml with autostart = true only; serde
;     fills every other field from Config::default(). The Run value still
;     passes --minimized, so login autostart is hidden even though the saved
;     start_minimized default is false. An existing config is never
;     overwritten, so a user's choices survive upgrades.
;   * Silent install and uninstall stop a running core and window instead of
;     prompting, and abort with a non-zero exit code if either stays locked.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include "MUI2.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif

!ifndef VI_VERSION
  !define VI_VERSION "${VERSION}.0"
!endif

; `${__FILEDIR__}` has a trailing separator only when the script path has a
; directory part, so append one unconditionally to keep both forms valid.
;
; The separator must be a backslash: `File` splits the path at the last
; backslash to find the file name, so a trailing forward slash makes it report
; "no files found" even though the file exists. A doubled backslash is
; harmless when `${__FILEDIR__}` already ends with one.
!define PACKAGING "${__FILEDIR__}\"

!ifndef SRCDIR
  !define SRCDIR "${PACKAGING}../../target/release"
!endif

; The self-contained window publish folder. Default matches a local
; `windows/ui/scripts/publish.ps1` run; CI passes an absolute /DWINDOWDIR.
!ifndef WINDOWDIR
  !define WINDOWDIR "${PACKAGING}../../windows/ui/artifacts/publish/win-x64"
!endif

!if /FileExists "${WINDOWDIR}\Wandpad.HostWindow.exe"
!else
  !error "No Host window payload at ${WINDOWDIR}. Run windows/ui/scripts/publish.ps1 or pass /DWINDOWDIR=<publish dir>."
!endif

!define APP_NAME "Wandpad"
!define APP_EXE "wandpad.exe"
!define WINDOW_EXE "Wandpad.HostWindow.exe"
!define WINDOW_SUBDIR "window"
!define APP_ID "dev.wandpad.Host"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_VALUE "Wandpad"
!define AUMID_KEY "Software\Classes\AppUserModelId\${APP_ID}"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wandpad"
!define APP_KEY "Software\Wandpad"

Name "${APP_NAME}"
OutFile "Wandpad-${VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Wandpad"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
BrandingText "${APP_NAME} ${VERSION}"
VIProductVersion "${VI_VERSION}"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APP_NAME} Host installer"
VIAddVersionKey "FileVersion" "${VI_VERSION}"
VIAddVersionKey "LegalCopyright" "MIT licensed"

!define MUI_ABORTWARNING
!define MUI_ICON "${PACKAGING}wandpad.ico"
!define MUI_UNICON "${PACKAGING}wandpad.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Start Wandpad now"
!define MUI_FINISHPAGE_LINK "Windows install and troubleshooting notes"
!define MUI_FINISHPAGE_LINK_LOCATION "https://github.com/FoxRed-cmd/wandpad/blob/main/docs/windows.md"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${PACKAGING}../../LICENSE-MIT"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Create a .lnk and stamp System.AppUserModel.ID onto it. NSIS cannot write
; the property itself, so the script does both. The shortcut path is passed to
; PowerShell as an argument after -File; -File treats arguments as literal
; strings, so `$` or a backtick in the user's profile path is not expanded.
!macro SetAumid SHORTCUT
  DetailPrint "Registering ${SHORTCUT} for Windows notifications"
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\set-aumid.ps1" -ShortcutPath "${SHORTCUT}" -TargetPath "$INSTDIR\${APP_EXE}" -Aumid "${APP_ID}" -IconPath "$INSTDIR\wandpad.ico"'
  Pop $0
  Pop $1
  ${If} $0 != "0"
    DetailPrint "Could not create ${SHORTCUT} (exit $0): $1"
    MessageBox MB_ICONEXCLAMATION|MB_OK "Windows could not create or register the Wandpad shortcut. Reinstalling Wandpad may fix this." /SD IDOK
  ${EndIf}
!macroend

; Set $0 to "running" when the process holds its executable open. Interactive
; mode asks the user to quit it; silent mode stops it with taskkill because
; nobody can answer a prompt, and aborts with a non-zero exit code if it
; still cannot replace the binary. The core and the window each get a
; function, and the uninstaller needs its own copies, hence the prefix.
;
; `relativePath` is inside $INSTDIR and `imageName` is what taskkill /IM takes.
!macro DefineCheckRunning functionName relativePath imageName
Function ${functionName}
  StrCpy $0 ""
  IfFileExists "$INSTDIR\${relativePath}" 0 done
  ClearErrors
  FileOpen $1 "$INSTDIR\${relativePath}" a
  IfErrors 0 writable
  ${If} ${Silent}
    DetailPrint "Stopping the running ${imageName}"
    nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /IM "${imageName}"'
    Pop $2
    Pop $3
    Sleep 750
    ClearErrors
    FileOpen $1 "$INSTDIR\${relativePath}" a
    IfErrors 0 writable
    SetErrorLevel 2
    Abort
  ${EndIf}
  StrCpy $0 "running"
  Goto done
writable:
  FileClose $1
done:
FunctionEnd
!macroend

!insertmacro DefineCheckRunning CheckHostRunning "${APP_EXE}" "${APP_EXE}"
!insertmacro DefineCheckRunning CheckWindowRunning "${WINDOW_SUBDIR}\${WINDOW_EXE}" "${WINDOW_EXE}"
!insertmacro DefineCheckRunning un.CheckHostRunning "${APP_EXE}" "${APP_EXE}"
!insertmacro DefineCheckRunning un.CheckWindowRunning "${WINDOW_SUBDIR}\${WINDOW_EXE}" "${WINDOW_EXE}"

; The install and uninstall initialisers share this guard. Inside the installer
; it ends the script; the uninstaller keeps the app installed. Silent mode
; returns here with nothing to prompt about because a check either stopped its
; process or aborted.
!macro HostRunningGuard hostFunction windowFunction message
  SetShellVarContext current
  StrCpy $0 ""
  Call ${hostFunction}
  ${If} $0 != "running"
    Call ${windowFunction}
  ${EndIf}
  ${If} $0 == "running"
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "${message}" /SD IDOK IDOK +2
    Abort
  ${EndIf}
!macroend

Function .onInit
  !insertmacro HostRunningGuard CheckHostRunning CheckWindowRunning "Wandpad or its window is running. Quit it from the tray, then click OK to continue, or Cancel to abort the installation."
FunctionEnd

Section "Wandpad Host and window" SEC_APP
  SectionIn RO

  SetOutPath "$INSTDIR"
  File "${SRCDIR}\${APP_EXE}"
  File "${PACKAGING}wandpad.ico"
  File "${PACKAGING}set-aumid.ps1"

  ; Replace the window payload on every install and upgrade. A plain File /r
  ; copy would leave files an older release no longer ships, and the window
  ; would run against a mixed payload. host/src/window.rs looks beside the
  ; core first and then in this folder; the window's CoreExecutable walks up
  ; one directory to find wandpad.exe.
  RMDir /r "$INSTDIR\${WINDOW_SUBDIR}"
  SetOutPath "$INSTDIR\${WINDOW_SUBDIR}"
  File /r "${WINDOWDIR}\*.*"
  SetOutPath "$INSTDIR"

  ; First install only: seed autostart and nothing else. serde's defaults fill
  ; port, sensitivity, host_layout and start_minimized, so these values stay
  ; owned by config.rs instead of being duplicated here. The Run value passes
  ; --minimized, which is what keeps the login launch hidden.
  ;
  ; An existing config means an upgrade (or a deliberately customised
  ; install). Leave it untouched. If its Run value still exists, rewrite it to
  ; this install directory so a relocated install does not keep the old path;
  ; if it is absent, the user disabled autostart and it stays absent.
  IfFileExists "$APPDATA\Wandpad\config.toml" config_exists
    CreateDirectory "$APPDATA\Wandpad"
    FileOpen $0 "$APPDATA\Wandpad\config.toml" w
    FileWrite $0 "autostart = true$\r$\n"
    FileClose $0
    WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" '"$INSTDIR\${APP_EXE}" --minimized'
    Goto run_done
  config_exists:
    ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_VALUE}"
    StrCmp $0 "" run_done
    WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" '"$INSTDIR\${APP_EXE}" --minimized'
  run_done:

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Start Menu shortcut and folder. The script creates the .lnk and stamps
  ; the exact AUMID toast identity at this path.
  CreateDirectory "$SMPROGRAMS\Wandpad"
  !insertmacro SetAumid "$SMPROGRAMS\Wandpad\Wandpad.lnk"
  CreateShortCut "$SMPROGRAMS\Wandpad\Uninstall Wandpad.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\wandpad.ico" 0

  ; Register the same AUMID with a display name and icon so toasts show a
  ; Wandpad identity even though the executable has no embedded icon.
  WriteRegStr HKCU "${AUMID_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${AUMID_KEY}" "IconUri" "$INSTDIR\${APP_EXE}"

  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Wandpad"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Wandpad contributors"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\wandpad.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Desktop shortcut" SEC_DESKTOP
  !insertmacro SetAumid "$DESKTOP\Wandpad.lnk"
  ; Remember that this installer owns the desktop shortcut. Uninstall removes
  ; it only when this marker is set, never a user's unrelated Wandpad.lnk.
  WriteRegStr HKCU "${APP_KEY}" "DesktopShortcut" "1"
SectionEnd

LangString DESC_SEC_APP ${LANG_ENGLISH} "The Wandpad Host and its window, Start Menu shortcut and login autostart. Required."
LangString DESC_SEC_DESKTOP ${LANG_ENGLISH} "Add a Wandpad shortcut to the desktop."

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_APP} $(DESC_SEC_APP)
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} $(DESC_SEC_DESKTOP)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function un.onInit
  !insertmacro HostRunningGuard un.CheckHostRunning un.CheckWindowRunning "Wandpad or its window is running. Quit it from the tray, then click OK to continue, or Cancel to keep it installed."
FunctionEnd

Section "Uninstall"
  ; Read the ownership marker before the APP_KEY itself is deleted.
  ReadRegStr $0 HKCU "${APP_KEY}" "DesktopShortcut"

  DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${AUMID_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"

  Delete "$SMPROGRAMS\Wandpad\Wandpad.lnk"
  Delete "$SMPROGRAMS\Wandpad\Uninstall Wandpad.lnk"
  RMDir "$SMPROGRAMS\Wandpad"
  ${If} $0 == "1"
    Delete "$DESKTOP\Wandpad.lnk"
  ${EndIf}

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\wandpad.ico"
  Delete "$INSTDIR\set-aumid.ps1"
  Delete "$INSTDIR\uninstall.exe"
  ; The window payload is installer-owned as a whole; remove the folder that
  ; holds the self-contained .NET and Windows App SDK files, never the whole
  ; install directory, so a customised InstallDir keeps unrelated files.
  RMDir /r "$INSTDIR\${WINDOW_SUBDIR}"
  RMDir "$INSTDIR"

  ; User data is settings, saved Pairings and the Host certificate. Keep it
  ; by default so a reinstall keeps working; ask before deleting it. Silent
  ; uninstall defaults to No.
  IfSilent keep_user_data
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete your Wandpad settings, Pairings and Host certificate in $\"$APPDATA\Wandpad$\"?$\r$\n$\r$\nChoose No to keep them for a future reinstall." /SD IDNO IDNO keep_user_data
  RMDir /r "$APPDATA\Wandpad"
keep_user_data:
SectionEnd
