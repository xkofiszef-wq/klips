; The Klips installer: only for this user, so Windows does not ask for an administrator. Built by build.ps1.
Unicode true
!include MUI2.nsh
!include WinVer.nsh
!include x64.nsh

Name "Klips"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Klips"
InstallDirRegKey HKCU "${GONE}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64
ManifestDPIAware true
BrandingText "Klips ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Klips"
VIAddVersionKey FileDescription "Klips installer"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "ffmpeg inside: GNU GPL 3"

!define MUI_ICON "klips.ico"
!define MUI_UNICON "klips.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\klips.exe"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DESKTOP_ICON)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopIcon
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
; The first language is for everyone whose Windows speaks neither.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Polish"

LangString DESKTOP_ICON ${LANG_ENGLISH} "Put an icon on the desktop"
LangString DESKTOP_ICON ${LANG_POLISH} "Dodaj ikonę na pulpicie"
LangString TOO_OLD ${LANG_ENGLISH} "Klips needs 64-bit Windows 10 or 11."
LangString TOO_OLD ${LANG_POLISH} "Klips potrzebuje 64-bitowego Windows 10 albo 11."
LangString RUNNING ${LANG_ENGLISH} "Klips is running. Right-click its dot next to the clock, choose Quit, then try again."
LangString RUNNING ${LANG_POLISH} "Klips jest włączony. Kliknij prawym przyciskiem jego kropkę obok zegara, wybierz zamknięcie i spróbuj ponownie."
LangString WEBVIEW ${LANG_ENGLISH} "This PC is missing WebView2 from Microsoft, and Klips cannot show its window without it. Open Microsoft's download page?"
LangString WEBVIEW ${LANG_POLISH} "Na tym komputerze brakuje WebView2 od Microsoftu, a bez niego Klips nie pokaże okna. Otworzyć stronę Microsoftu z pobieraniem?"
LangString FORGET ${LANG_ENGLISH} "Also remove the settings and albums of Klips? Your clips stay where they are."
LangString FORGET ${LANG_POLISH} "Usunąć też ustawienia i albumy Klipsa? Twoje klipy zostaną na swoim miejscu."

; A recording may be going on, so nobody gets closed by force.
!macro WaitUntilClosed
	${If} ${FileExists} "$INSTDIR\klips.exe"
		ClearErrors
		FileOpen $0 "$INSTDIR\klips.exe" a
		${DoWhile} ${Errors}
			MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(RUNNING)" /SD IDCANCEL IDRETRY +3
				SetErrorLevel 2
				Quit
			ClearErrors
			FileOpen $0 "$INSTDIR\klips.exe" a
		${Loop}
		FileClose $0
	${EndIf}
!macroend

Function .onInit
	${IfNot} ${RunningX64}
	${OrIfNot} ${AtLeastWin10}
		MessageBox MB_ICONSTOP "$(TOO_OLD)" /SD IDOK
		SetErrorLevel 1
		Quit
	${EndIf}
FunctionEnd

Function DesktopIcon
	CreateShortcut "$DESKTOP\Klips.lnk" "$INSTDIR\klips.exe" "" "$INSTDIR\klips.ico"
FunctionEnd

Section
	!insertmacro WaitUntilClosed
	SetOutPath "$INSTDIR"
	File "${EXE}"
	File "klips.ico"
	File "${FFMPEG}\bin\ffmpeg.exe"
	File "/oname=ffmpeg-license.txt" "${FFMPEG}\LICENSE"
	File "/oname=ffmpeg-readme.txt" "${FFMPEG}\README.txt"
	File "/oname=archivo-license.txt" "..\ui\archivo-OFL.txt"
	CreateShortcut "$SMPROGRAMS\Klips.lnk" "$INSTDIR\klips.exe" "" "$INSTDIR\klips.ico"
	WriteUninstaller "$INSTDIR\uninstall.exe"

	WriteRegStr HKCU "${GONE}" "DisplayName" "Klips"
	WriteRegStr HKCU "${GONE}" "DisplayVersion" "${VERSION}"
	WriteRegStr HKCU "${GONE}" "DisplayIcon" "$INSTDIR\klips.ico"
	WriteRegStr HKCU "${GONE}" "InstallLocation" "$INSTDIR"
	WriteRegStr HKCU "${GONE}" "UninstallString" '"$INSTDIR\uninstall.exe"'
	WriteRegStr HKCU "${GONE}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
	WriteRegDWORD HKCU "${GONE}" "NoModify" 1
	WriteRegDWORD HKCU "${GONE}" "NoRepair" 1
	SectionGetSize 0 $0
	WriteRegDWORD HKCU "${GONE}" "EstimatedSize" $0

	; Windows 11 always has WebView2, some copies of Windows 10 do not.
	SetRegView 32
	ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
	ReadRegStr $1 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
	SetRegView lastused
	${If} "$0$1" == ""
		MessageBox MB_YESNO|MB_ICONINFORMATION "$(WEBVIEW)" /SD IDNO IDNO +2
			ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/#download"
	${EndIf}
SectionEnd

; Only the files from above, never a whole folder: somebody may keep clips there.
Section Uninstall
	!insertmacro WaitUntilClosed
	Delete "$INSTDIR\klips.exe"
	Delete "$INSTDIR\klips.ico"
	Delete "$INSTDIR\ffmpeg.exe"
	Delete "$INSTDIR\ffmpeg-license.txt"
	Delete "$INSTDIR\ffmpeg-readme.txt"
	Delete "$INSTDIR\archivo-license.txt"
	Delete "$INSTDIR\uninstall.exe"
	Delete "$INSTDIR\klips.new.exe"
	Delete "$INSTDIR\klips.new.txt"
	Delete "$INSTDIR\klips.old.exe"
	Delete "$INSTDIR\klips.bad.txt"
	RMDir "$INSTDIR"
	Delete "$SMPROGRAMS\Klips.lnk"
	Delete "$DESKTOP\Klips.lnk"
	DeleteRegKey HKCU "${GONE}"

	; Another copy of Klips may start with Windows, that one stays.
	ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Klips"
	${If} $0 == '"$INSTDIR\klips.exe" --hidden'
		DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Klips"
	${EndIf}

	MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION "$(FORGET)" /SD IDNO IDNO keep
		Delete "$LOCALAPPDATA\Klips\settings.json"
		Delete "$LOCALAPPDATA\Klips\library.json"
		Delete "$LOCALAPPDATA\Klips\link.key"
		Delete "$LOCALAPPDATA\Klips\sound.wav"
		Delete "$LOCALAPPDATA\Klips\klips.log"
		RMDir /r "$LOCALAPPDATA\Klips\strips"
		RMDir /r "$LOCALAPPDATA\Klips\sounds"
		RMDir /r "$LOCALAPPDATA\Klips\webview"
		RMDir "$LOCALAPPDATA\Klips"
	keep:
SectionEnd
