; The shell, CLI and process host must be siblings. Never look on PATH for them.
!macro IEvolveNoLink PATH
  System::Call 'kernel32::GetFileAttributesW(w "${PATH}") i .r1'
  ${If} $1 != -1
    IntOp $1 $1 & 0x400
    ${If} $1 != 0
      MessageBox MB_OK|MB_ICONSTOP "Choose a folder without links." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
!macroend

!macro IEvolveCheckFile PATH
  !insertmacro IEvolveNoLink "${PATH}"
  ${If} ${FileExists} "${PATH}"
    System::Call 'kernel32::CreateFileW(w "${PATH}", i 0xC0000000, i 0, p 0, i 3, i 0x00200000, p 0) p .r0'
    ${If} $0 == -1
      MessageBox MB_OK|MB_ICONSTOP "Close iEvolve and its command-line sessions first." /SD IDOK
      Abort
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
  ${EndIf}
!macroend

!macro IEvolveCheckInstall
  !insertmacro IEvolveNoLink "$INSTDIR"
  !insertmacro IEvolveNoLink "$INSTDIR\linux"
  !insertmacro IEvolveNoLink "$INSTDIR\ievolve.install"
  !insertmacro IEvolveNoLink "$INSTDIR\uninstall.exe"
  !insertmacro IEvolveNoLink "$INSTDIR\LICENSE"
  !insertmacro IEvolveNoLink "$INSTDIR\linux\ievolve-host.py"
  !insertmacro IEvolveNoLink "$INSTDIR\linux\ievolve-agent.py"
  !insertmacro IEvolveNoLink "$INSTDIR\linux\ievolve-mcp.py"
  ClearErrors
  FileOpen $0 "$INSTDIR\ievolve.install" r
  IfErrors ievolve_invalid
  FileRead $0 $1
  FileClose $0
  StrCmp $1 "${BUNDLEID}" 0 ievolve_invalid
  ReadRegStr $1 HKCU "${MANUPRODUCTKEY}" ""
  StrCmp $1 "$INSTDIR" 0 ievolve_invalid
  !insertmacro IEvolveCheckFile "$INSTDIR\${MAINBINARYNAME}.exe"
  !insertmacro IEvolveCheckFile "$INSTDIR\ievolve.exe"
  !insertmacro IEvolveCheckFile "$INSTDIR\ievolve-host.exe"
  Goto ievolve_ready
ievolve_invalid:
  MessageBox MB_OK|MB_ICONSTOP "This folder does not match the registered installation." /SD IDOK
  Abort
ievolve_ready:
!macroend

!macro NSIS_HOOK_PREINSTALL
  !if "${INSTALLMODE}" != "currentUser"
    !error "iEvolve requires a per-user install."
  !endif
  !insertmacro IEvolveNoLink "$INSTDIR"
  ; A directory from another product must never be claimed by this installer.
  ${If} ${FileExists} "$INSTDIR\ievolve.install"
    !insertmacro IEvolveCheckInstall
  ${Else}
    FindFirst $0 $1 "$INSTDIR\*"
    ${While} $1 != ""
      ${If} $1 != "."
      ${AndIf} $1 != ".."
        FindClose $0
        MessageBox MB_OK|MB_ICONSTOP "Choose an empty folder for iEvolve." /SD IDOK
        Abort
      ${EndIf}
      FindNext $0 $1
    ${EndWhile}
    FindClose $0
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !searchparse "${MAINBINARYSRCPATH}" "" IEVOLVE_TOOLS "${MAINBINARYNAME}.exe"
  SetOutPath "$INSTDIR"
  File "${IEVOLVE_TOOLS}ievolve.exe"
  File "${IEVOLVE_TOOLS}ievolve-host.exe"
  File "${TAURIDIR}\..\LICENSE"
  SetOutPath "$INSTDIR\linux"
  File "${IEVOLVE_TOOLS}ievolve-host.py"
  File "${IEVOLVE_TOOLS}ievolve-agent.py"
  File "${IEVOLVE_TOOLS}ievolve-mcp.py"
  SetOutPath "$INSTDIR"
  ClearErrors
  FileOpen $0 "$INSTDIR\ievolve.install" w
  IfErrors 0 +2
    Abort
  FileWrite $0 "${BUNDLEID}"
  FileClose $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro IEvolveCheckInstall
  ${IfNot} ${FileExists} "$INSTDIR\uninstall.exe"
    Abort
  ${EndIf}
  ; The interactive Tauri page offers removal of the desktop cache. Keep it
  ; by default and always keep the state shared with the command-line client.
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
  Delete "$INSTDIR\ievolve.exe"
  Delete "$INSTDIR\ievolve-host.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\linux\ievolve-host.py"
  Delete "$INSTDIR\linux\ievolve-agent.py"
  Delete "$INSTDIR\linux\ievolve-mcp.py"
  RMDir "$INSTDIR\linux"
  Delete "$INSTDIR\ievolve.install"
  ClearErrors
!macroend

; Remove only the remembered path for this installation. Leave preferences alone.
!macro NSIS_HOOK_POSTUNINSTALL
  ReadRegStr $1 HKCU "${MANUPRODUCTKEY}" ""
  ${If} $1 == "$INSTDIR"
  ${AndIf} $UpdateMode <> 1
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" ""
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
  ${EndIf}
!macroend
