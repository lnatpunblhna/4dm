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
InstallDirRegKey HKCU "${UNKEY}" "InstallLocation"
!define MUI_ABORTWARNING
!define MUI_ICON "..\assets\4dm.ico"
!define MUI_UNICON "..\assets\4dm.ico"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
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
  ; Refuse to overwrite another program or unrelated license files.
  IfFileExists "$INSTDIR\4dm.exe" 0 check_files
  IfFileExists "$INSTDIR\Uninstall.exe" safe
  check_files:
  IfFileExists "$INSTDIR\4dm.exe" collision
  IfFileExists "$INSTDIR\Uninstall.exe" collision
  IfFileExists "$INSTDIR\LICENSE" collision
  IfFileExists "$INSTDIR\LICENSE-LUCIDE" collision
  IfFileExists "$INSTDIR\LICENSE-AUDIO" collision safe
  collision:
  MessageBox MB_OK|MB_ICONSTOP "此目录已有同名文件，请为 4dm 选择单独的安装目录。" /SD IDOK
  SetErrorLevel 3
  Abort
  safe:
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
  SetOutPath "$INSTDIR"
  File "${SOURCE}\4dm.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  ; Silent /D= staging can opt out of shortcuts and registration.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/ISOLATED" $1
  IfErrors +2
  Goto done
  ClearErrors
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
  ; An old or isolated installation must not remove a newer installation's shortcuts.
  ReadRegStr $0 HKCU "${UNKEY}" "InstallLocation"
  StrCmp "$INSTDIR" "$0" 0 files
  Delete "$SMPROGRAMS\4dm.lnk"
  Delete "$DESKTOP\4dm.lnk"
  DeleteRegKey HKCU "${UNKEY}"
  files:
  ; Legacy versions only installed these files in the default directory.
  StrCmp "$INSTDIR" "$LOCALAPPDATA\Programs\4dm" 0 licenses
  Delete "$INSTDIR\ffmpeg\bin\ffmpeg.exe"
  RMDir "$INSTDIR\ffmpeg\bin"
  Delete "$INSTDIR\ffmpeg\LICENSE"
  Delete "$INSTDIR\ffmpeg\configure-flags.txt"
  Delete "$INSTDIR\ffmpeg\README.txt"
  Delete "$INSTDIR\ffmpeg\SOURCES.md"
  Delete "$INSTDIR\ffmpeg\ffmpeg-9.1.tar.xz"
  Delete "$INSTDIR\ffmpeg\ffmpeg-9.1.tar.xz.asc"
  RMDir "$INSTDIR\ffmpeg"
  licenses:
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\LICENSE-LUCIDE"
  Delete "$INSTDIR\LICENSE-AUDIO"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
