Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor zlib
Name "4dm"
!ifdef LITE
OutFile "${SOURCE}\4dm-Setup-x64-Lite.exe"
!else
OutFile "${SOURCE}\4dm-Setup-x64.exe"
!endif
InstallDir "$LOCALAPPDATA\Programs\4dm"
BrandingText "4dm  ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "4dm"
VIAddVersionKey "FileDescription" "4dm Windows x64"
VIAddVersionKey "LegalCopyright" "4dm contributors"
VIAddVersionKey "FileVersion" "${VERSION}"
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\4dm"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\4dm.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
  ${IfNot} ${RunningX64}
    Abort
  ${EndIf}
FunctionEnd

Section
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ; Never replace a running client. An update may have just requested exit.
  StrCpy $1 100
  wait_client:
  IfFileExists "$INSTDIR\4dm.exe" 0 ready
  ClearErrors
  FileOpen $0 "$INSTDIR\4dm.exe" a
  IfErrors busy
  FileClose $0
  Goto ready
  busy:
  Sleep 100
  IntOp $1 $1 - 1
  IntCmp $1 0 locked locked wait_client
  locked:
  MessageBox MB_OK|MB_ICONSTOP "请先退出所有 4dm 客户端，再运行安装包。" /SD IDOK
  SetErrorLevel 2
  Abort
  ready:
  SetOverwrite on
  File "${SOURCE}\LICENSE"
  File "${SOURCE}\LICENSE-LUCIDE"
  File "${SOURCE}\native-audio\LICENSE-AUDIO"
!ifndef LITE
  SetOutPath "$INSTDIR\ffmpeg"
  File "${SOURCE}\ffmpeg\LICENSE"
  File "${SOURCE}\ffmpeg\configure-flags.txt"
  File "${SOURCE}\ffmpeg\README.txt"
  File "${SOURCE}\ffmpeg\SOURCES.md"
  File "${SOURCE}\ffmpeg\ffmpeg-9.1.tar.xz"
  File "${SOURCE}\ffmpeg\ffmpeg-9.1.tar.xz.asc"
  SetOutPath "$INSTDIR\ffmpeg\bin"
  File "${SOURCE}\ffmpeg\bin\ffmpeg.exe"
!endif
  SetOutPath "$INSTDIR"
  File "${SOURCE}\4dm.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ; An explicit /D= alternate directory creates an isolated test install.
  StrCmp "$INSTDIR" "$LOCALAPPDATA\Programs\4dm" 0 done
  CreateShortcut "$SMPROGRAMS\4dm.lnk" "$INSTDIR\4dm.exe"
  CreateShortcut "$DESKTOP\4dm.lnk" "$INSTDIR\4dm.exe"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "4dm"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\4dm.exe"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  ${GetParameters} $0
  ${GetOptions} $0 "/UPDATE" $1
  IfErrors done
  Exec '"$INSTDIR\4dm.exe"'
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  ClearErrors
  Delete "$INSTDIR\4dm.exe"
  IfErrors 0 remove
  MessageBox MB_OK|MB_ICONSTOP "请先退出 4dm。" /SD IDOK
  SetErrorLevel 2
  Abort
  remove:
  StrCmp "$INSTDIR" "$LOCALAPPDATA\Programs\4dm" 0 files
  Delete "$SMPROGRAMS\4dm.lnk"
  Delete "$DESKTOP\4dm.lnk"
  DeleteRegKey HKCU "${UNKEY}"
  files:
!ifndef LITE
  Delete "$INSTDIR\ffmpeg\bin\ffmpeg.exe"
  RMDir "$INSTDIR\ffmpeg\bin"
  Delete "$INSTDIR\ffmpeg\LICENSE"
  Delete "$INSTDIR\ffmpeg\configure-flags.txt"
  Delete "$INSTDIR\ffmpeg\README.txt"
  Delete "$INSTDIR\ffmpeg\SOURCES.md"
  Delete "$INSTDIR\ffmpeg\ffmpeg-9.1.tar.xz"
  Delete "$INSTDIR\ffmpeg\ffmpeg-9.1.tar.xz.asc"
  RMDir "$INSTDIR\ffmpeg"
!endif
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\LICENSE-LUCIDE"
  Delete "$INSTDIR\LICENSE-AUDIO"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
