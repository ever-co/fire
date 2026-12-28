; SPDX-License-Identifier: Apache-2.0
; =============================================================================
;  Ever Fire — the Windows installer of the desktop app (spec F17, D-F17-32).
;
;  For the person, with no administrator: everything goes into
;  %LOCALAPPDATA%\Programs\Ever Fire, the folder install.ps1 uses, so the two ways of
;  installing are one install with one record (installed.txt, install.json).
;
;  It places the desktop program, the web view's loader beside it, fire.exe, fire-helper.exe,
;  fire-launch.exe and the release's manifest; then `fire install --method desktop` makes the
;  placed programs an install (the state root, the install manifest, the per-user service),
;  the desktop program writes its own sign-in entry, and a Start menu entry and the
;  application's identity for notifications are registered. Nothing is downloaded.
;
;  Built in the pipeline by `makensis`, from the folder `cargo xtask desktop-bundle` staged
;  and checked against the release's manifest:
;
;    makensis -DSTAGE=<folder> -DOUTFILE=<file> -DVERSION=<version> -DFILE_VERSION=<a.b.c.d>
;             -DARCH=<x86_64|aarch64> -DSIGNED=<true|false> [-DSIGN_COMMAND=<program>]
;             -INPUTCHARSET UTF8 packaging/windows/installer.nsi
;
;  SIGNED is the release manifest's own `signed`. An installer of an unsigned release says so
;  and asks before it installs; run silently (/S) it installs only with /UNSIGNED. That is
;  install.ps1's -Unsigned, for a window.
;
;  The uninstaller, run silently (uninstall.exe /S), copies itself to the temporary folder and
;  returns at once, as every NSIS uninstaller does: its exit code then says nothing. A script
;  that needs the result runs it in place: uninstall.exe /S _?=<the install's folder>.
;
;  SIGN_COMMAND, when given, is run on the uninstaller as it is made and on the finished
;  installer, each with the file as its one argument (Authenticode, the publisher's certificate).
; =============================================================================

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!ifndef STAGE
  !error "STAGE is not given: the folder `cargo xtask desktop-bundle` staged"
!endif
!ifndef OUTFILE
  !error "OUTFILE is not given: the installer to write"
!endif
!ifndef VERSION
  !error "VERSION is not given: the release's version"
!endif
!ifndef FILE_VERSION
  !error "FILE_VERSION is not given: the release's version as four numbers"
!endif
!ifndef ARCH
  !error "ARCH is not given: x86_64 or aarch64"
!endif
!ifndef SIGNED
  !error "SIGNED is not given: true or false, as release.json says"
!endif

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!define PRODUCT "Ever Fire"
!define PUBLISHER "Ever Co. LTD"
; The application's identity (spec F16, D-F16-12): the one its notifications are shown under.
!define APP_ID "co.ever.fire"
!define DESKTOP "ever-fire-desktop.exe"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_ID}"
!define IDENTITY_KEY "Software\Classes\AppUserModelId\${APP_ID}"

Name "${PRODUCT}"
OutFile "${OUTFILE}"
; One place, the same as install.ps1's: no page asks for another.
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT}"
ShowInstDetails show
ShowUninstDetails show
BrandingText "Ever Fire™ ${VERSION}"

VIProductVersion "${FILE_VERSION}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileDescription" "${PRODUCT} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright 2026 Ever Co. LTD and contributors. Apache License 2.0."
VIAddVersionKey "LegalTrademarks" "Ever Fire™ is a trademark of Ever Co. LTD"

!ifdef SIGN_COMMAND
  !uninstfinalize '"${SIGN_COMMAND}" "%1"' = 0
  !finalize '"${SIGN_COMMAND}" "%1"' = 0
!endif

!define MUI_ICON "${STAGE}/ever-fire.ico"
!define MUI_UNICON "${STAGE}/ever-fire.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Ever Fire™ ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "This installs Ever Fire for you alone, in your own folder. No administrator is asked for.$\r$\n$\r$\nIt places the desktop app and the fire program, registers Fire to start when you sign in, and adds Ever Fire to the Start menu.$\r$\n$\r$\nEver Fire is free software under the Apache License 2.0. It comes as is, without any warranty, and you use it at your own risk.$\r$\n$\r$\nEver Fire™ is a trademark of Ever Co. LTD."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${DESKTOP}"
!define MUI_FINISHPAGE_RUN_TEXT "Open Ever Fire"
!insertmacro MUI_PAGE_FINISH

!define MUI_UNCONFIRMPAGE_TEXT_TOP "This takes back what Ever Fire set up on this computer and removes its programs. Your models, settings and journals are kept where they are."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; The time this run began, for the names of programs renamed aside.
Var Stamp
; "yes" when no Ever Fire was in the folder before this run.
Var Fresh

; Places one staged file. A program that runs cannot be replaced, but it can be renamed: it is
; renamed aside, as install.ps1 and Fire's own updater do, and Fire removes it at its next update.
!macro Place NAME
  ${If} ${FileExists} "$INSTDIR\${NAME}"
    Delete "$INSTDIR\${NAME}"
    ${If} ${FileExists} "$INSTDIR\${NAME}"
      Rename "$INSTDIR\${NAME}" "$INSTDIR\.${NAME}.$Stamp.old"
    ${EndIf}
  ${EndIf}
  File "/oname=${NAME}" "${STAGE}/${NAME}"
!macroend

; Ends the service's server of this install when asking did not end it: the last resort, for
; an install whose own programs leave it running (a launcher that keeps no job of D-F17-83, a
; `fire stop` that asks through the lock alone). Only the server the service started is ended,
; `fire.exe serve --service` of this folder: a `fire` command a person runs is never ended. It
; is done by the system's own PowerShell (the 64-bit one: this program is 32-bit and cannot
; read a 64-bit program's path).
!macro EndServerProcess
  System::Call 'kernel32::SetEnvironmentVariable(t "EVER_FIRE_PROGRAM", t "$INSTDIR\fire.exe")'
  nsExec::Exec `"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq 'fire.exe' -and $$_.ExecutablePath -eq $$env:EVER_FIRE_PROGRAM -and $$_.CommandLine -like '* serve --service*' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force }"`
  Pop $0
  Sleep 1500
!macroend

Function .onInit
  ; One place, whatever the command line says (/D=): install.ps1 has no other either.
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCT}"

  ; The installer's own program is 32-bit and runs on every Windows; what it installs does not.
  !if "${ARCH}" == "aarch64"
    ${IfNot} ${IsNativeARM64}
      MessageBox MB_OK|MB_ICONSTOP "This installer is for Windows on ARM64, and this computer is not one. Use the x86_64 installer." /SD IDOK
      SetErrorLevel 2
      Quit
    ${EndIf}
  !else
    ${IfNot} ${IsNativeAMD64}
      ${If} ${IsNativeARM64}
        MessageBox MB_OK|MB_ICONSTOP "This installer is for Intel and AMD processors, and this computer has an ARM64 one. Use the aarch64 installer." /SD IDOK
      ${Else}
        MessageBox MB_OK|MB_ICONSTOP "Ever Fire needs 64-bit Windows." /SD IDOK
      ${EndIf}
      SetErrorLevel 2
      Quit
    ${EndIf}
  !endif

  !if "${SIGNED}" != "true"
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/UNSIGNED" $1
    ${If} ${Errors}
      ${If} ${Silent}
        ; Nobody to ask: an unsigned build is not installed unless the command line says so.
        SetErrorLevel 2
        Quit
      ${EndIf}
      MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "This build of Ever Fire is not signed by a key Fire trusts, so nothing shows who made it. It is for testing.$\r$\n$\r$\nInstall it anyway?" IDYES unsigned_accepted
      SetErrorLevel 2
      Quit
      unsigned_accepted:
    ${EndIf}
  !endif
FunctionEnd

Section "Ever Fire" Main
  SectionIn RO
  SetShellVarContext current
  SetOutPath "$INSTDIR"

  StrCpy $Fresh "yes"
  ${If} ${FileExists} "$INSTDIR\${DESKTOP}"
    StrCpy $Fresh "no"
  ${EndIf}

  ; Over an install that runs: the service is stopped and the server asked to end, so that the
  ; new service starts the new fire. The programs asked are that install's own; where their stop
  ; leaves the server running, it is ended.
  ${If} ${FileExists} "$INSTDIR\fire.exe"
    DetailPrint "Stopping Fire, if it runs: fire service stop, fire stop"
    nsExec::ExecToLog '"$INSTDIR\fire.exe" service stop'
    Pop $0
    nsExec::ExecToLog '"$INSTDIR\fire.exe" stop'
    Pop $0
    ClearErrors
    FileOpen $0 "$INSTDIR\fire.exe" a
    ${If} ${Errors}
      DetailPrint "Fire still runs with nothing to stop: ending it"
      !insertmacro EndServerProcess
    ${Else}
      FileClose $0
    ${EndIf}
  ${EndIf}

  ${GetTime} "" "LS" $0 $1 $2 $3 $4 $5 $6
  StrCpy $Stamp "$2$1$0$4$5$6"

  !insertmacro Place "${DESKTOP}"
  !insertmacro Place "WebView2Loader.dll"
  !insertmacro Place "fire.exe"
  !insertmacro Place "fire-helper.exe"
  !insertmacro Place "fire-launch.exe"
  !insertmacro Place "release.json"
  ; The document's own payload: `fire install` refuses one left here by another release.
  !insertmacro Place "release.payload.json"
  !insertmacro Place "ever-fire.ico"
  !insertmacro Place "LICENSE.txt"
  !insertmacro Place "NOTICE.txt"
  !insertmacro Place "THIRD-PARTY-NOTICES.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; The record install.ps1 reads, holding what install.ps1 itself places and no more: its
  ; -Uninstall then takes back Fire and leaves the app, its entries and this uninstaller, which
  ; Settings > Apps still removes. Listing them here would leave entries that point at nothing.
  FileOpen $9 "$INSTDIR\installed.txt" w
  FileWriteUTF16LE /BOM $9 "$INSTDIR\fire.exe$\r$\n"
  FileWriteUTF16LE $9 "$INSTDIR\fire-helper.exe$\r$\n"
  FileWriteUTF16LE $9 "$INSTDIR\fire-launch.exe$\r$\n"
  FileWriteUTF16LE $9 "$INSTDIR\release.json$\r$\n"
  FileWriteUTF16LE $9 "$INSTDIR\release.payload.json$\r$\n"
  FileWriteUTF16LE $9 "$INSTDIR\install.json$\r$\n"
  FileClose $9

  ; `fire install` checks the placed programs against the release, makes the state root and the
  ; install manifest and registers the per-user service (D-F17-31).
  DetailPrint "Making this an install: fire install --method desktop"
  !if "${SIGNED}" == "true"
    nsExec::ExecToLog '"$INSTDIR\fire.exe" install --method desktop --release "$INSTDIR\release.json"'
  !else
    nsExec::ExecToLog '"$INSTDIR\fire.exe" install --method desktop --release "$INSTDIR\release.json" --unsigned'
  !endif
  Pop $0
  ${If} $0 == 48
    DetailPrint "Fire is installed and its service is not registered: the app runs Fire while it is open, and fire service install registers it when you can."
  ${ElseIf} $0 != 0
    DetailPrint "fire install ended with $0."
    MessageBox MB_OK|MB_ICONSTOP "Ever Fire was not installed: fire install ended with $0. What it said is in the details. The files are in $INSTDIR; uninstall.exe there removes them." /SD IDOK
    SetErrorLevel 1
    Abort "fire install ended with $0"
  ${EndIf}

  ; The app's own sign-in entry (spec F16, D-F16-15), written by the app itself. Only a first
  ; install turns it on: over an install, it stays as the person left it.
  ${If} $Fresh == "yes"
    ExecWait '"$INSTDIR\${DESKTOP}" --open-at-sign-in on' $0
    ${If} $0 != 0
      DetailPrint "The app's sign-in entry was not written; its menu's Open at sign-in turns it on."
    ${EndIf}
  ${EndIf}

  ; The Start menu entry, and the identity the system shows the app's notifications under.
  CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\${DESKTOP}" "" "$INSTDIR\ever-fire.ico" 0
  WriteRegStr HKCU "${IDENTITY_KEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${IDENTITY_KEY}" "IconUri" "$INSTDIR\ever-fire.ico"

  ; Settings > Apps.
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\ever-fire.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" "$0"
SectionEnd

Function un.onInit
  ; An uninstaller removes the install it sits in. A copy of it run from anywhere else would
  ; take the real install's entries away and leave its programs: it is refused.
  ${IfNot} ${FileExists} "$INSTDIR\${DESKTOP}"
  ${AndIfNot} ${FileExists} "$INSTDIR\fire.exe"
  ${AndIfNot} ${FileExists} "$INSTDIR\installed.txt"
    MessageBox MB_OK|MB_ICONSTOP "No Ever Fire install is in $INSTDIR. Remove Ever Fire from Windows' installed apps, or run the uninstall.exe of the install's own folder." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
FunctionEnd

Section "Uninstall"
  SetShellVarContext current

  ; 1. The app is not running: a program that runs cannot be removed.
  app_check:
  ${If} ${FileExists} "$INSTDIR\${DESKTOP}"
    ClearErrors
    FileOpen $0 "$INSTDIR\${DESKTOP}" a
    ${If} ${Errors}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Ever Fire is open. Quit it from its icon by the clock (Quit), then press Retry." /SD IDCANCEL IDRETRY app_check
      SetErrorLevel 1
      Abort "Ever Fire is open; nothing was removed."
    ${EndIf}
    FileClose $0
    ; 2. The app's own sign-in entry, removed by the app itself.
    ExecWait '"$INSTDIR\${DESKTOP}" --open-at-sign-in off' $0
  ${EndIf}

  ; 3. What Fire did, taken back as the person: the service stopped and removed, every setup
  ;    undone (D-F17-47). Exit 3: there is no state root, so there was nothing to take back.
  ;    The server is asked to end first, in order; `fire uninstall` then stops the service and
  ;    waits until no server of the root is left (D-F17-83).
  ${If} ${FileExists} "$INSTDIR\fire.exe"
    DetailPrint "Asking Fire to end, if it runs: fire stop"
    nsExec::ExecToLog '"$INSTDIR\fire.exe" stop'
    Pop $0
    DetailPrint "Taking back what Ever Fire did: fire uninstall"
    nsExec::ExecToLog '"$INSTDIR\fire.exe" uninstall'
    Pop $0
    ${If} $0 != 0
    ${AndIf} $0 != 3
      MessageBox MB_OK|MB_ICONSTOP "fire uninstall ended with $0; the programs were not removed. What is left is in the details." /SD IDOK
      SetErrorLevel 1
      Abort "fire uninstall ended with $0; the programs were not removed."
    ${EndIf}
  ${EndIf}

  ; Nothing is removed while a fire still runs: a program that runs cannot be removed. It is
  ; asked to end twice more; the service's server that still runs then is ended. A `fire`
  ; command a person runs is left, and said.
  StrCpy $7 0
  server_check:
  ${If} ${FileExists} "$INSTDIR\fire.exe"
    ClearErrors
    FileOpen $0 "$INSTDIR\fire.exe" a
    ${If} ${Errors}
      ${If} $7 < 3
        IntOp $7 $7 + 1
        ${If} $7 < 3
          nsExec::Exec '"$INSTDIR\fire.exe" stop'
          Pop $0
          Sleep 2000
        ${Else}
          DetailPrint "Fire still runs with nothing to stop: ending it"
          !insertmacro EndServerProcess
        ${EndIf}
        Goto server_check
      ${EndIf}
      MessageBox MB_OK|MB_ICONSTOP "A fire command of this install is still at work (a download, a setup, a server you started). Let it end, then uninstall again. The service and the sign-in entry are already removed; the programs are not." /SD IDOK
      SetErrorLevel 1
      Abort "Fire is still running; the programs were not removed."
    ${EndIf}
    FileClose $0
  ${EndIf}

  ; 4. A helper whose ledger still holds a change on this machine is kept: the ledger is the
  ;    only record of how to undo it (D-F17-18).
  StrCpy $8 "remove"
  ${If} ${FileExists} "$INSTDIR\fire-helper.exe"
    nsExec::ExecToLog '"$INSTDIR\fire-helper.exe" --open'
    Pop $0
    ${If} $0 != 0
      StrCpy $8 "keep"
      DetailPrint "The helper's ledger holds changes still on this machine, or could not be read: the helper is kept, so that they can be undone."
    ${EndIf}
  ${EndIf}

  ; 5. What the install placed, what a swap renamed aside, and the two documents Fire wrote.
  ;    The programs first: one that could not be removed is named, and the uninstaller and its
  ;    entry stay, to be run again.
  Delete "$INSTDIR\${DESKTOP}"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\fire.exe"
  Delete "$INSTDIR\fire-launch.exe"
  ${If} $8 == "remove"
    Delete "$INSTDIR\fire-helper.exe"
  ${EndIf}
  StrCpy $6 ""
  ${If} ${FileExists} "$INSTDIR\${DESKTOP}"
    StrCpy $6 "$6 ${DESKTOP}"
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\WebView2Loader.dll"
    StrCpy $6 "$6 WebView2Loader.dll"
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\fire.exe"
    StrCpy $6 "$6 fire.exe"
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\fire-launch.exe"
    StrCpy $6 "$6 fire-launch.exe"
  ${EndIf}
  ${If} $6 != ""
    MessageBox MB_OK|MB_ICONSTOP "These could not be removed, because something still uses them:$6. Close what uses them, then uninstall again." /SD IDOK
    SetErrorLevel 1
    Abort "Not removed:$6"
  ${EndIf}
  Delete "$INSTDIR\release.json"
  Delete "$INSTDIR\release.payload.json"
  Delete "$INSTDIR\install.json"
  Delete "$INSTDIR\installed.txt"
  Delete "$INSTDIR\ever-fire.ico"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\NOTICE.txt"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\.*.old"
  ${If} ${FileExists} "$INSTDIR\.*.old"
    DetailPrint "Left in $INSTDIR: a program an update renamed aside, which still runs. Remove the folder once it has ended."
  ${EndIf}
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ; 6. The app's own folders (spec F16, D-F16-18): its log and the web view's folder.
  RMDir /r "$LOCALAPPDATA\${PRODUCT}\logs"
  RMDir /r "$LOCALAPPDATA\${PRODUCT}\webview"
  RMDir "$LOCALAPPDATA\${PRODUCT}"

  ; 7. The Start menu entry, the identity and the entry in Settings > Apps.
  Delete "$SMPROGRAMS\${PRODUCT}.lnk"
  DeleteRegKey HKCU "${IDENTITY_KEY}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"

  DetailPrint "Ever Fire is uninstalled. Your state root (models, settings, journals) is kept where it was."
SectionEnd
