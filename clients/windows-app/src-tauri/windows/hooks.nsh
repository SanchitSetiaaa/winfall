; Winfall's additions to the Tauri NSIS installer.
;
; The uninstaller already removes the app, its shortcuts and the "start with
; Windows" entry. When the person ticks "Delete the application data" (and
; this is not an update), it also removes what Winfall keeps outside the
; install folder: the keys saved in Windows Credential Manager (removed by
; Winfall itself, which knows their names) and the settings, history and log
; in %APPDATA%\Winfall.

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
      nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --forget-keys'
      Pop $0
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$APPDATA\Winfall"
  ${EndIf}
!macroend
