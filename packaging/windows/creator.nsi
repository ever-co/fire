; SPDX-License-Identifier: Apache-2.0
; Installs the Creator only. Never opens a drive or launches a writer.
Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!ifndef STAGE
  !error "The staged Windows folder is required"
!endif
!ifndef OUTFILE
  !error "A new installer filename is required"
!endif
!ifndef VERSION
  !error "Set a unique package version"
!endif
!ifdef DEVELOPMENT
  !define TITLE "Ever Fire USB Creator (development)"
!else
  !define TITLE "Ever Fire USB Creator"
  !ifndef SIGN_COMMAND
    !error "Production installers require a publisher signing command"
  !endif
  !uninstfinalize '"${SIGN_COMMAND}" "%1"' = 0
  !finalize '"${SIGN_COMMAND}" "%1"' = 0
!endif
!define ENTRY "Software\Microsoft\Windows\CurrentVersion\Uninstall\EverFireCreator-${VERSION}"
!define LINK "$SMPROGRAMS\${TITLE} ${VERSION}.lnk"
Name "${TITLE} ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${TITLE}\${VERSION}"
ShowInstDetails show
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Function .onInit
  SetShellVarContext current
  ; Do not accept /D= as a way to install into existing user data.
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${TITLE}\${VERSION}"
  IfFileExists "$INSTDIR\*.*" occupied
  IfFileExists "${LINK}" occupied
  !ifdef DEVELOPMENT
    MessageBox MB_YESNO|MB_ICONEXCLAMATION "This is an unsigned development build of Ever Fire USB Creator. Install it for your Windows account? No drive will be written." /SD IDNO IDYES ready
    Abort
  !else
    MessageBox MB_OKCANCEL "Install Ever Fire USB Creator for your Windows account? No drive will be written." /SD IDCANCEL IDOK ready
    Abort
  !endif
  occupied:
    MessageBox MB_OK|MB_ICONSTOP "This version is already present. Choose a newer installer or remove the existing version first." /SD IDOK
    Abort
  ready:
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  SetOverwrite off
  File "${STAGE}/fire-usb.exe"
  File "${STAGE}/ever-fire-usb-creator.exe"
  File "${STAGE}/WebView2Loader.dll"
  File "${STAGE}/LICENSE.txt"
  File "${STAGE}/NOTICE.txt"
  File "${STAGE}/THIRD-PARTY-NOTICES.txt"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "${LINK}" "$INSTDIR\ever-fire-usb-creator.exe"
  WriteRegStr HKCU "${ENTRY}" "DisplayName" "${TITLE}"
  WriteRegStr HKCU "${ENTRY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ENTRY}" "DisplayIcon" "$INSTDIR\ever-fire-usb-creator.exe"
  WriteRegStr HKCU "${ENTRY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${ENTRY}" "NoModify" 1
  WriteRegDWORD HKCU "${ENTRY}" "NoRepair" 1
  IfErrors failed
  Goto done
  failed:
    MessageBox MB_OK|MB_ICONSTOP "Creator installation could not finish. Close other copies and check access to the install folder." /SD IDOK
    Abort
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  StrCmp $INSTDIR "$LOCALAPPDATA\Programs\${TITLE}\${VERSION}" +2
    Abort
  Delete "${LINK}"
  Delete "$INSTDIR\fire-usb.exe"
  Delete "$INSTDIR\ever-fire-usb-creator.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\NOTICE.txt"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${ENTRY}"
SectionEnd
