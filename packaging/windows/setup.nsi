Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\NuxShot"
!define MUI_ICON "${STAGE}\nuxshot.ico"
!define MUI_UNICON "${STAGE}\nuxshot.ico"
Name "NuxShot ${VERSION}"
OutFile "${SETUP}"
InstallDir "$LOCALAPPDATA\Programs\NuxShot"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "NuxShot"
VIAddVersionKey "FileDescription" "NuxShot Windows x64 Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "See LICENSE"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\nuxshot.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
    ExecWait '"$SYSDIR\taskkill.exe" /F /T /IM nuxshot.exe'
    Sleep 300
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "NuxShot requires 64-bit Windows." /SD IDOK
        Abort
    ${EndIf}
FunctionEnd

Function un.onInit
    ExecWait '"$SYSDIR\taskkill.exe" /F /T /IM nuxshot.exe'
    Sleep 300
FunctionEnd

Section "NuxShot"
    SetOutPath "$INSTDIR"
    File /oname=nuxshot.exe "${BINARY}"
    File "..\..\LICENSE"
    File "${STAGE}\THIRD-PARTY-LICENSES.txt"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    Delete "$SMPROGRAMS\NuxShot - *.lnk"
    CreateShortcut "$SMPROGRAMS\NuxShot.lnk" "$INSTDIR\nuxshot.exe"
    CreateShortcut "$SMPROGRAMS\NuxShot - 区域截图.lnk" "$INSTDIR\nuxshot.exe" "capture"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "NuxShot"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\nuxshot.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    Delete "$SMPROGRAMS\NuxShot.lnk"
    Delete "$SMPROGRAMS\NuxShot - *.lnk"
    Delete "$INSTDIR\nuxshot.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
    Delete "$INSTDIR\Uninstall.exe"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    RMDir "$INSTDIR"
SectionEnd
