; Per-user x64 installer. Leave the user's settings, cache and imported files in place.
Unicode true
Target amd64-unicode
RequestExecutionLevel user
ManifestDPIAware true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!ifndef INPUT
  !error "Pass -DINPUT=path-to-release"
!endif
!ifndef OUTPUT
  !error "Pass -DOUTPUT=installer-path"
!endif
Name "SpotiLyrics"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\SpotiLyrics"
InstallDirRegKey HKCU "Software\SpotiLyrics" "InstallLocation"
SetCompressor /SOLID lzma
SetCompressorDictSize 32
ShowInstDetails show
ShowUninstDetails show
VIProductVersion "0.3.0.7"
VIAddVersionKey "ProductName" "SpotiLyrics"
VIAddVersionKey "CompanyName" "SpotiLyrics"
VIAddVersionKey "FileVersion" "0.3.0.7"
VIAddVersionKey "ProductVersion" "0.3.0"
VIAddVersionKey "FileDescription" "SpotiLyrics Setup (x64)"
VIAddVersionKey "LegalCopyright" "SpotiLyrics contributors"
!define MUI_ICON "..\..\assets\spotilyrics.ico"
!define MUI_UNICON "..\..\assets\spotilyrics.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\spotilyrics.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "TradChinese"
!define UNREG "Software\Microsoft\Windows\CurrentVersion\Uninstall\SpotiLyrics"
Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "SpotiLyrics requires Windows 10 or newer." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  SetShellVarContext current
FunctionEnd
Section "SpotiLyrics"
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${INPUT}\spotilyrics.exe"
  File "${INPUT}\spotilyrics-engine.exe"
  SetOutPath "$INSTDIR\Notices"
  File "${INPUT}\LICENSE"
  File "${INPUT}\LICENSE-Backgrounds.txt"
  File "${INPUT}\LICENSE-Lyrics.txt"
  File "${INPUT}\LICENSE-ICU4X.txt"
  File "${INPUT}\LICENSE.OpenCC"
  File "${INPUT}\LICENSE.fmmseg"
  File "${INPUT}\NOTICE-OpenCC"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "$SMPROGRAMS\SpotiLyrics"
  CreateShortcut "$SMPROGRAMS\SpotiLyrics\SpotiLyrics.lnk" "$INSTDIR\spotilyrics.exe"
  CreateShortcut "$SMPROGRAMS\SpotiLyrics\SpotiLyrics Demo.lnk" "$INSTDIR\spotilyrics.exe" "--offline --demo"
  CreateShortcut "$DESKTOP\SpotiLyrics.lnk" "$INSTDIR\spotilyrics.exe"
  WriteRegStr HKCU "Software\SpotiLyrics" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNREG}" "DisplayName" "SpotiLyrics"
  WriteRegStr HKCU "${UNREG}" "DisplayVersion" "0.3.0"
  WriteRegStr HKCU "${UNREG}" "Publisher" "SpotiLyrics"
  WriteRegStr HKCU "${UNREG}" "DisplayIcon" "$INSTDIR\spotilyrics.exe"
  WriteRegStr HKCU "${UNREG}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNREG}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNREG}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNREG}" "NoModify" 1
  WriteRegDWORD HKCU "${UNREG}" "NoRepair" 1
SectionEnd
Section "Uninstall"
  SetRegView 64
  SetShellVarContext current
  Delete "$INSTDIR\spotilyrics.exe"
  Delete "$INSTDIR\spotilyrics-engine.exe"
  Delete "$INSTDIR\Notices\LICENSE"
  Delete "$INSTDIR\Notices\LICENSE-Backgrounds.txt"
  Delete "$INSTDIR\Notices\LICENSE-Lyrics.txt"
  Delete "$INSTDIR\Notices\LICENSE-ICU4X.txt"
  Delete "$INSTDIR\Notices\LICENSE.OpenCC"
  Delete "$INSTDIR\Notices\LICENSE.fmmseg"
  Delete "$INSTDIR\Notices\NOTICE-OpenCC"
  RMDir "$INSTDIR\Notices"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$SMPROGRAMS\SpotiLyrics\SpotiLyrics.lnk"
  Delete "$SMPROGRAMS\SpotiLyrics\SpotiLyrics Demo.lnk"
  RMDir "$SMPROGRAMS\SpotiLyrics"
  Delete "$DESKTOP\SpotiLyrics.lnk"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNREG}"
  DeleteRegValue HKCU "Software\SpotiLyrics" "InstallLocation"
  DeleteRegKey /ifempty HKCU "Software\SpotiLyrics"
SectionEnd
