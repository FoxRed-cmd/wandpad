; Wandpad per-user installer for Windows 10/11.
;
; Build after `cargo build --release`. Run makensis from this directory (or
; pass this script by absolute path: NSIS resolves relative file references
; against the script's directory, not the caller's):
;
;   cd packaging/windows
;   makensis /DVERSION=0.1.0 wandpad.nsi
;
; CI passes /DSRCDIR (an absolute path to the release directory), because its
; target directory is not the repository's default. See docs/windows.md for
; the behaviour this script implements.
;
; Design rules that the Host depends on:
;   * RequestExecutionLevel user: the installer must work without admin.
;   * Install under %LOCALAPPDATA%\Programs\Wandpad.
;   * The HKCU Run value must be exactly `"<exe>" --minimized`, the format
;     host/src/autostart.rs::windows_run_value writes.
;   * The Start Menu shortcut must carry AppUserModelID dev.wandpad.Host,
;     because host/src/notify.rs uses that id for toasts.
;   * A fresh install seeds config.toml with autostart = true and
;     start_minimized = true; the Host reconciles the Run value from that
;     config at startup and removes the value when autostart is false.
;     An existing config is never overwritten, so a user's choice survives
;     upgrades.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include "MUI2.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif

; `${__FILEDIR__}` has a trailing separator only when the script path has a
; directory part, so append one unconditionally to keep both forms valid.
!define PACKAGING "${__FILEDIR__}/"

!ifndef SRCDIR
  !define SRCDIR "${PACKAGING}../../target/release"
!endif

!define APP_NAME "Wandpad"
!define APP_EXE "wandpad.exe"
!define APP_ID "dev.wandpad.Host"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_VALUE "Wandpad"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wandpad"
!define APP_KEY "Software\Wandpad"

Name "${APP_NAME}"
OutFile "Wandpad-${VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Wandpad"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
BrandingText "${APP_NAME} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APP_NAME} Host installer"
VIAddVersionKey "FileVersion" "${VERSION}.0"
VIAddVersionKey "LegalCopyright" "MIT licensed"

!define MUI_ABORTWARNING
!define MUI_ICON "${PACKAGING}wandpad.ico"
!define MUI_UNICON "${PACKAGING}wandpad.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Start Wandpad now (it opens in the notification area)"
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

; Stamp System.AppUserModel.ID onto a .lnk. NSIS cannot do this itself.
!macro SetAumid SHORTCUT
  DetailPrint "Registering ${SHORTCUT} for Windows notifications"
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\set-aumid.ps1" -ShortcutPath "${SHORTCUT}" -TargetPath "$INSTDIR\${APP_EXE}" -Aumid "${APP_ID}" -IconPath "$INSTDIR\wandpad.ico"'
  Pop $0
  Pop $1
  ${If} $0 != "0"
    DetailPrint "Could not stamp the AppUserModelID (exit $0): $1"
    MessageBox MB_ICONEXCLAMATION|MB_OK "The shortcut was created, but Windows toast notifications could not be registered. Reinstalling Wandpad may fix this." /SD IDOK
  ${EndIf}
!macroend

; Refuse to install over a running Host. Opening the executable for append
; fails with a sharing violation while the image is loaded and changes
; nothing otherwise, so it needs no process-listing plugin.
Function .onInit
  SetShellVarContext current
  IfSilent done
  IfFileExists "$INSTDIR\${APP_EXE}" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\${APP_EXE}" a
  IfErrors running
  FileClose $0
  Goto done
running:
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Wandpad is running. Quit it from the tray, then click OK to continue, or Cancel to abort the installation." /SD IDOK IDOK done
  Abort
done:
FunctionEnd

Section "Wandpad Host" SEC_APP
  SectionIn RO

  SetOutPath "$INSTDIR"
  File "${SRCDIR}/${APP_EXE}"
  File "${PACKAGING}wandpad.ico"
  File "${PACKAGING}set-aumid.ps1"

  ; First install only: seed a config that agrees with the Run value this
  ; script writes. The Host removes a Run value whose config says
  ; autostart = false, so writing the value without this file would make
  ; autostart silently disappear on first launch.
  ;
  ; An existing config means an upgrade (or a deliberately customised
  ; install). Leave it untouched: its autostart/start_minimized choices and
  ; port stay as the user saved them, and the Host reconciles the Run value
  ; from them at startup.
  IfFileExists "$APPDATA\Wandpad\config.toml" config_exists
    CreateDirectory "$APPDATA\Wandpad"
    FileOpen $0 "$APPDATA\Wandpad\config.toml" w
    FileWrite $0 "port = 17321$\r$\n"
    FileWrite $0 "sensitivity = 1.0$\r$\n"
    FileWrite $0 'host_layout = "us"$\r$\n'
    FileWrite $0 "autostart = true$\r$\n"
    FileWrite $0 "start_minimized = true$\r$\n"
    FileClose $0
    WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" '"$INSTDIR\${APP_EXE}" --minimized'
  config_exists:

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Start Menu shortcut and folder. The .lnk stays at this path so Windows
  ; finds the AUMID-bearing shortcut for toasts.
  CreateDirectory "$SMPROGRAMS\Wandpad"
  CreateShortCut "$SMPROGRAMS\Wandpad\Wandpad.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\wandpad.ico" 0 SW_SHOWNORMAL "" "Wandpad Host"
  CreateShortCut "$SMPROGRAMS\Wandpad\Uninstall Wandpad.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\wandpad.ico" 0
  !insertmacro SetAumid "$SMPROGRAMS\Wandpad\Wandpad.lnk"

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
  CreateShortCut "$DESKTOP\Wandpad.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\wandpad.ico" 0 SW_SHOWNORMAL "" "Wandpad Host"
  !insertmacro SetAumid "$DESKTOP\Wandpad.lnk"
SectionEnd

LangString DESC_SEC_APP ${LANG_ENGLISH} "The Wandpad Host, Start Menu shortcut and login autostart. Required."
LangString DESC_SEC_DESKTOP ${LANG_ENGLISH} "Add a Wandpad shortcut to the desktop."

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_APP} $(DESC_SEC_APP)
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} $(DESC_SEC_DESKTOP)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function un.onInit
  SetShellVarContext current
  IfSilent done
  IfFileExists "$INSTDIR\${APP_EXE}" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\${APP_EXE}" a
  IfErrors running
  FileClose $0
  Goto done
running:
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Wandpad is running. Quit it from the tray, then click OK to continue, or Cancel to keep it installed." /SD IDOK IDOK done
  Abort
done:
FunctionEnd

Section "Uninstall"
  DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"

  Delete "$SMPROGRAMS\Wandpad\Wandpad.lnk"
  Delete "$SMPROGRAMS\Wandpad\Uninstall Wandpad.lnk"
  RMDir "$SMPROGRAMS\Wandpad"
  Delete "$DESKTOP\Wandpad.lnk"

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\wandpad.ico"
  Delete "$INSTDIR\set-aumid.ps1"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ; User data is settings, saved Pairings and the Host certificate. Keep it
  ; by default so a reinstall keeps working; ask before deleting it. Silent
  ; uninstall defaults to No.
  IfSilent keep_user_data
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete your Wandpad settings, Pairings and Host certificate in $\"$APPDATA\Wandpad$\"?$\r$\n$\r$\nChoose No to keep them for a future reinstall." /SD IDNO IDNO keep_user_data
  RMDir /r "$APPDATA\Wandpad"
keep_user_data:
SectionEnd
